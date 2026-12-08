//! `leeway login` and `leeway logout`: sign in with a ChatGPT account, and explain the other services.

use leeway_providers::chatgpt::{self, Endpoints, Store};
use std::time::Duration;

/// Open `url` in the person's browser; the URL is printed as well, in case nothing opens.
pub fn open_browser(url: &str) {
    let tried = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).status()
    } else if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status()
    } else {
        std::process::Command::new("xdg-open").arg(url).status()
    };
    if !tried.map(|s| s.success()).unwrap_or(false) {
        eprintln!("(Could not open a browser; open the address above yourself.)");
    }
}

/// What to say for a service whose account sign-in Leeway doesn't offer, or that signs in another way.
pub fn other_service(service: &str) -> Option<&'static str> {
    Some(match service {
        "anthropic" | "claude" | "claude.ai" => {
            "Anthropic does not allow other apps to sign in with Claude.ai accounts or Claude subscriptions, so Leeway \
             doesn't offer it. Use an Anthropic API key (ANTHROPIC_API_KEY with --provider anthropic), or Claude on \
             Amazon Bedrock (--provider bedrock) or Google Vertex AI (--provider vertex)."
        }
        "google" | "gemini" | "antigravity" => {
            "Google does not allow third-party apps to use its Antigravity account sign-in, so Leeway doesn't offer \
             Google account sign-in. Use Vertex AI (--provider vertex, signed in with `gcloud auth application-default login`), or a \
             Gemini API key through --provider openai-chat."
        }
        "github" | "copilot" => {
            "GitHub Copilot sign-in is offered only to apps GitHub partners with, and Leeway isn't one, so it isn't \
             available."
        }
        "aws" | "bedrock" => {
            "Bedrock uses your AWS sign-in: run `aws sso login` (or `aws configure`), or set AWS_BEARER_TOKEN_BEDROCK to a \
             Bedrock API key. Then use --provider bedrock."
        }
        "gcloud" | "vertex" => "Vertex AI uses your Google Cloud sign-in: run `gcloud auth application-default login`, then use --provider vertex.",
        "azure" | "azure-openai" => {
            "Azure OpenAI uses your Azure sign-in: run `az login` (or set AZURE_OPENAI_API_KEY), set AZURE_OPENAI_ENDPOINT, \
             then use --provider azure-openai."
        }
        _ => return None,
    })
}

pub fn status() -> i32 {
    let path = chatgpt::default_path();
    match Store::load(&path) {
        Ok(s) => match s.active() {
            Some(a) if a.signed_in() => {
                println!("ChatGPT: signed in as {}", a.label());
                for other in s.accounts.iter().filter(|x| x.sub != a.sub) {
                    println!("  also registered: {}{}", other.label(), if other.signed_in() { "" } else { " (signed out)" });
                }
                0
            }
            Some(a) => {
                println!("ChatGPT: signed out ({} is registered; `leeway login chatgpt` signs back in)", a.label());
                1
            }
            None => {
                println!("ChatGPT: not signed in (`leeway login chatgpt`)");
                1
            }
        },
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

pub fn login(service: &str, new: bool, account: Option<&str>, no_browser: bool) -> i32 {
    let service = service.to_lowercase();
    if service != "chatgpt" && service != "openai" {
        match other_service(&service) {
            Some(msg) => {
                println!("{msg}");
                return if matches!(service.as_str(), "aws" | "bedrock" | "gcloud" | "vertex" | "azure" | "azure-openai") { 0 } else { 2 };
            }
            None => {
                eprintln!("Unknown service {service:?}. `leeway login chatgpt` signs in with a ChatGPT account.");
                return 2;
            }
        }
    }
    let ep = Endpoints::default();
    let path = chatgpt::default_path();
    let open = |url: &str| {
        println!("Sign in to ChatGPT in your browser. If it doesn't open, go to:\n\n{url}\n");
        if !no_browser {
            open_browser(url);
        }
    };
    match chatgpt::login(&ep, &path, account, new, &open, Duration::from_secs(10 * 60)) {
        Ok(a) => {
            println!("Signed in to ChatGPT as {}. Use it with --provider chatgpt, or \"provider\": \"chatgpt\" in config.json.", a.label());
            if let Ok(list) = chatgpt::models(&ep, &a.access_token) {
                if !list.is_empty() {
                    println!("Models on this plan:");
                    for (slug, name) in list {
                        println!("  {slug:<24} {name}");
                    }
                }
            }
            0
        }
        Err(e) => {
            eprintln!("ChatGPT sign-in failed: {e}");
            1
        }
    }
}

pub fn logout(service: &str) -> i32 {
    if !matches!(service.to_lowercase().as_str(), "chatgpt" | "openai") {
        eprintln!("Only ChatGPT sign-in is kept by Leeway; sign out of {service} with its own tools.");
        return 2;
    }
    match chatgpt::logout(&Endpoints::default(), &chatgpt::default_path()) {
        Ok((who, true)) => {
            println!("Signed out of ChatGPT ({who}).");
            0
        }
        Ok((who, false)) => {
            println!(
                "Signed out of ChatGPT ({who}) on this computer, but OpenAI did not confirm the session was revoked. You \
                 can disconnect Leeway in ChatGPT's settings."
            );
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
