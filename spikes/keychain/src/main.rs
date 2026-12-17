//! Phase 0 keychain spike (P0.4). Throwaway code. User interaction is disabled, so a read that
//! would show a Keychain prompt fails with errSecInteractionNotAllowed (-25308) instead.
//!
//! Usage: spike-keychain <write|read|delete> <legacy|protected> [value]
//! `legacy` is the file-based login keychain; `protected` is the data-protection keychain that
//! flutter_secure_storage 10 uses on macOS by default.

use security_framework::{os::macos::keychain::SecKeychain, passwords::{self, PasswordOptions}};

const SERVICE: &str = "com.paulsnow.rustymediascanner.spike";
const ACCOUNT: &str = "phase0-keychain-spike";
/// Set at compile time so a rebuild can produce a different binary (a different code signature).
const BUILD: &str = match option_env!("SPIKE_BUILD") { Some(b) => b, None => "a" };

fn options(variant: &str) -> PasswordOptions {
    let mut options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
    if variant == "protected" { options.use_protected_keychain(); }
    options
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (action, variant) = (args[0].as_str(), args[1].as_str());
    let _no_prompts = SecKeychain::disable_user_interaction().expect("disable user interaction");
    let result = match action {
        "write" => passwords::set_generic_password_options(args[2].as_bytes(), options(variant)).map(|()| "written".to_string()),
        "read" => passwords::generic_password(options(variant)).map(|v| format!("read {:?}", String::from_utf8_lossy(&v))),
        "delete" => passwords::delete_generic_password_options(options(variant)).map(|()| "deleted".to_string()),
        _ => panic!("unknown action"),
    };
    match result {
        Ok(message) => println!("build {BUILD}, {action} {variant}: {message}"),
        Err(e) => println!("build {BUILD}, {action} {variant}: error {} ({e})", e.code()),
    }
}
