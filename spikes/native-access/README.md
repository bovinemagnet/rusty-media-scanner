# Folder grant and camera spike (P0.4)

This is throwaway code. It is a standalone Cargo package with its own `[workspace]`. `check.sh` builds it into a sandboxed, ad-hoc-signed app (`com.paulsnow.rustymediascanner.spike`) and runs one check through Launch Services. The check needs a person: one to choose a folder, the other to approve the camera prompt.

```sh
./check.sh folder   # choose a folder, e.g. a rip library; then a new process restores the bookmark
./check.sh camera   # approve the prompt; SPIKE_CAMERA=1 ./check.sh camera tries the next camera
```

Each run prints `PASS …` or `FAIL …`.

- **Folder:** the second line shows whether the security-scoped bookmark still grants access after a relaunch. This is what the Flutter app does through `rip_library_bookmark`.
- **Camera:** the output names the cameras it found, and the size and format of one captured frame.

Crates:
- `objc2-app-kit` and `objc2-foundation` 0.3.2 (Zlib OR Apache-2.0 OR MIT) for the picker and bookmarks;
- `nokhwa` 0.10.11 (Apache-2.0) with AVFoundation for the camera.

Bookmark resolution and the start and stop access calls need `unsafe` blocks. `nokhwa` pulls in the old `block` 0.1.6 crate, which Cargo warns a future Rust will reject.

To undo the spike's effects:
- delete `~/Library/Containers/com.paulsnow.rustymediascanner.spike`;
- run `tccutil reset Camera com.paulsnow.rustymediascanner.spike`.
