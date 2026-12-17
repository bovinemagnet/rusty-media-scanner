# Keychain spike (P0.4)

This is throwaway code. It is a standalone Cargo package with its own `[workspace]`, using `security-framework` 3.7.0. It writes, reads and deletes one generic password under its own service name, `com.paulsnow.rustymediascanner.spike`. It never touches the Flutter app's items. User interaction is disabled, so a read that would prompt fails instead of showing a dialog.

```sh
./run.sh "$(mktemp -d)"
```

`REPORT.md` records the run used in decision record 0003.
