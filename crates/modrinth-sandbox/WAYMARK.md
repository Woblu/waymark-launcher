# Where this comes from

This is `packages/modrinth-sandbox` from [modrinth/code](https://github.com/modrinth/code) at commit `40db6f53103793ff08b8b725e09094a7091bba91`, by Rinth, Inc. and contributors, used under its MIT or Apache 2.0 licence (`LICENSE-MIT`, `LICENSE-APACHE`). It's a copy because Modrinth doesn't publish the crate on its own.

What's different here:

- `Cargo.toml` stands on its own instead of using Modrinth's workspace.
- The C interface (`src/ffi`), its header and the examples are left out.
- `SandboxCommand::allow_elevation` says whether Windows may ask for administrator rights, and `ElevationDeclined` tells when the player said no.
- `MinecraftCommand` takes the sandbox's name and description, so Waymark Launcher and the Modrinth App don't share one.

Building it needs a JDK, because `build.rs` builds the small Java agent in `agent/` with Gradle. The jar is kept in the `target` folder afterwards.

To take a newer version, copy the folder again and redo the changes above.
