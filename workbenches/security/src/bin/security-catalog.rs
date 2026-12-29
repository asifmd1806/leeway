//! Internal helper bundled with the Security skill. No Leeway CLI, desktop or daemon process required.

fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(leeway_workbench_security::catalog_command::main() as u8)
}
