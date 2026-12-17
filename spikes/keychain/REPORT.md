# Keychain spike: report (2026-12-18)

Apple M4 Pro, macOS 27.2.1. There are no code-signing identities on this Mac (`security find-identity -v -p codesigning` reports 0), so every binary is ad-hoc signed. The output of `./run.sh <work dir>`:

```text
## 1. Login (file-based) keychain, ad-hoc-signed CLI
build a, write legacy: written
build a, read legacy: read "secret-1"
(new process, same binary)
build a, read legacy: read "secret-1"
(rebuilt binary, so a different ad-hoc signature)
build b, read legacy: error -25293 (The user name or passphrase you entered is not correct.)
build a, delete legacy: deleted
## 2. Data-protection keychain (flutter_secure_storage's default), ad-hoc-signed CLI
build a, write protected: error -34018 (A required entitlement is not present.)
## 3. Packaged .app, ad-hoc signed, provisional bundle ID
<work>/Spike.app: replacing existing signature
Identifier=com.paulsnow.rustymediascanner
Signature=adhoc
TeamIdentifier=not set
build a, write protected: error -34018 (A required entitlement is not present.)
build a, write legacy: written
build a, read legacy: read "secret-4"
build a, delete legacy: deleted
## Clean-up check
no spike item left in the login keychain
```

Findings:

1. **The login keychain works with `security-framework` from safe Rust**: writing, reading, reading again after a relaunch, and deleting.
   - Its access list trusts only the code signature that created the item. With an ad-hoc signature, every rebuild is a new identity.
   - With user interaction disabled, the rebuilt binary is refused with `-25293` (errSecAuthFailed), not the `-25308` (errSecInteractionNotAllowed) the source comment anticipated. That interaction would bring up a prompt is inferred from the login keychain's access-list behaviour; it was deliberately not tried.
   - This is the problem the Flutter source works around for `rip_library_path`.
   - A stable Developer ID signature avoids it for released builds. Debug builds should use a separate service name or an in-memory store.
2. **The data-protection keychain needs entitlements that ad-hoc signing cannot grant.**
   - It refuses with `-34018` (missing entitlement), both for a CLI and for a packaged, ad-hoc-signed `.app` with the provisional bundle ID.
   - Flutter's `flutter_secure_storage` 10.3.1 uses this keychain by default: generic passwords, service `flutter_secure_storage_service`, account = key.
   - Its items belong to the Flutter app's team and bundle access group, so another app identity is expected not to read them. This was not tested, because it would need Flutter's signing identity, and the spike deliberately does not touch Flutter's items.
3. **Still open** (owner: user): proving "packaged keychain access" needs a signing identity (Apple Development or Developer ID) and a decision on the keychain flavour.
   - The login keychain is simpler and works today with a stable signature.
   - The data-protection keychain matches Flutter and iOS behaviour, but needs a team ID and the `keychain-access-groups` entitlement.
   - Either way, credentials are re-entered on migration, not copied (source audit §3a).
4. **Unsafe code:** none in the spike. `security-framework` 3.7.0 (MIT OR Apache-2.0) exposes safe APIs. `use_protected_keychain` needs the crate's `OSX_10_15` feature.
