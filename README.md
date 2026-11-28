# AniCraft export_video scale scope fix

Fixes Rust compiler error E0425 at `crates/engine/src/cmds_file.rs` in `export_video`: the movie branch uses `scale`, which wasn't bound locally.

The file uses the `cmds_file.rs` version from the `anicraft_layer_motion_blur_20261119_1935.zip` patch, and changes only `export_video` scale initialization:

```rust
let scale = scale_param(p)?;
let view = View::stage(&s.doc, scale);
```

Unpack the ZIP into `C:\Users\papoi\Documents\GitHub\anicraft` preserving directories. Do not replace other files.

Check from repository root:

```bat
cargo check -p anicraft-engine
cargo check -p anicraft --features python
scripts\build\build.cmd
```

This repair was verified by source inspection but not a Rust build (Cargo unavailable in the execution environment).
