//! Installing, finding and removing workbenches, and what a session gets from one. One test, because it points
//! LEEWAY_HOME at a temporary folder for the whole process.

use leeway_core::plugin::{Plugin, Registry};
use leeway_core::workbench::{self, Workbench};
use leeway_core::Config;
use serde_json::json;
use std::path::Path;

fn write(dir: &Path, name: &str, title: &str) {
    std::fs::create_dir_all(dir.join("skills/look")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({
            "name": name,
            "description": format!("{title} things"),
            "tools": [{"name": format!("{name}_go"), "command": "echo go"}],
            "workbench": {"title": title, "instructions": "INSTRUCTIONS.md", "starters": ["Start"],
                          "panels": [{"id": "p", "command": "echo '{}'"}]}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("INSTRUCTIONS.md"), format!("Use the {title} tools.")).unwrap();
    std::fs::write(dir.join("skills/look/SKILL.md"), "---\nname: look\ndescription: Look closely.\n---\nLook.").unwrap();
}

#[test]
fn install_use_and_uninstall() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("LEEWAY_HOME", home.path());
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("chem"), "chem", "Chem");
    write(&src.path().join("bio-folder"), "bio", "Bio");

    assert!(workbench::installed().is_empty());
    let cfg = Config::default();
    assert!(workbench::active(&cfg).is_empty());

    let w = workbench::install(&src.path().join("chem"), false).unwrap();
    assert_eq!(w.plugin.dir, home.path().join("workbenches/chem"));
    assert!(workbench::install(&src.path().join("chem"), false).unwrap_err().to_string().contains("already installed"));
    workbench::install(&src.path().join("chem"), true).unwrap();
    // Installed under the name its plugin.json gives, not its folder's.
    workbench::install(&src.path().join("bio-folder"), false).unwrap();
    assert!(home.path().join("workbenches/bio/plugin.json").is_file());
    assert_eq!(workbench::active(&cfg), ["bio", "chem"]);
    let only = Config { workbenches: Some(vec!["chem".into()]), ..Config::default() };
    assert_eq!(workbench::active(&only), ["chem"]);

    // A plugin folder that is not a workbench is refused.
    let plain = src.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("plugin.json"), "{\"name\": \"plain\"}").unwrap();
    assert!(workbench::install(&plain, false).unwrap_err().to_string().contains("not a workbench"));

    // What a session gets: tools marked with their workbench, skills, and the instructions in the first message.
    let chem: Workbench = workbench::find("chem").unwrap().unwrap();
    let mut r = Registry::core(&cfg, src.path());
    r.install(&chem.plugin as &dyn Plugin, &cfg).unwrap();
    assert_eq!(r.tool_origin("chem_go"), Some("chem"));
    assert_eq!(r.tool_origin("bash"), None);
    assert_eq!(r.instructions().len(), 1);
    let block = leeway_core::agent::context_block(&cfg, src.path(), &r);
    let inst = home.path().join("workbenches/chem/INSTRUCTIONS.md");
    assert!(block.contains(&format!("<workbench_instructions path=\"{}\">\nUse the Chem tools.\n</workbench_instructions>", inst.display())), "{block}");
    assert!(block.contains("- look: Look closely."));
    let parts = leeway_core::activity::parse_block(&block);
    assert_eq!(parts.files.iter().filter(|f| f.0 == "workbench_instructions").count(), 1);
    let info = chem.info();
    assert_eq!((info.skills.as_slice(), info.tools.as_slice()), (["look".to_string()].as_slice(), ["chem_go".to_string()].as_slice()));

    // Bundled files install the same way; paths may not leave the folder.
    let files: &[(&str, &[u8])] = &[("plugin.json", br#"{"workbench": {}}"#), ("bin/run.sh", b"#!/bin/sh\necho hi\n")];
    let w = workbench::install_files("tiny", files, false).unwrap();
    assert_eq!(w.title, "tiny");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(w.plugin.dir.join("bin/run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111);
    }
    assert!(workbench::install_files("evil", &[("../x", b"" as &[u8])], false).is_err());

    workbench::uninstall("bio").unwrap();
    workbench::uninstall("tiny").unwrap();
    assert!(workbench::uninstall("bio").is_err());
    assert!(workbench::uninstall("../chem").is_err());
    assert_eq!(workbench::active(&cfg), ["chem"]);
    assert!(home.path().join("workbenches/chem").is_dir());
}
