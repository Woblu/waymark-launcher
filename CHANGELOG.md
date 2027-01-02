# Changelog

Every release of Waymark Launcher, newest first. Versions with a hyphen, like 0.5.0-beta.1, are betas that only reach players who turned on beta versions.

## 0.7.0 (1 January 2027)

### Added
- Share an instance with friends and keep it up to date. The Share tab invites friends by name, or anyone with a code. They get the same mods and settings, including mods that aren't on a store. When you change something, look over the changes and send an update.
- Playing an instance someone shares with you asks about their updates first and shows what changed. The mods you added and the files you edited stay.
- Before a shared instance installs, you see what's in it and which files no store has scanned. You can install it in the sandbox, report it, or block whoever sent it.
- A sandbox for mods, in Settings and in each instance's settings. The game runs without access to the rest of your files, and you choose whether it gets the internet, Downloads, Documents or other folders. It can be on for every instance, or only for ones with mods no store knows. On Windows it asks for permission once.
- Try a mod with one click from its page. It opens in a throwaway instance with a new world, and you can keep it, add it to one of your instances or throw it away.
- The time machine, a walk through Minecraft's versions from 2009 to today. Pick one and play it.
- Each instance's landscape grows with it. Time played, how many mods it has and beating the ender dragon all show up in the picture, and you can save it as an image.
- Change the game's own settings without starting it: video, sound, controls and more, for one instance or for all of them.
- Edit screenshots. Crop, draw, add arrows and text, or cover something with pixels, then save a copy.
- The downloads list shows speed and time left, lets you cancel, and keeps what finished.
- Repair an instance from its menu. It checks every file and gets the broken ones again.
- More search filters in Discover, including leaving a category out.

### Fixed
- The Friends page didn't load if a friend had just made an account and hadn't been online for a minute yet.

## 0.6.0 (30 December 2026)

### Added
- World backups. The Worlds tab lists every backup of an instance's worlds, including ones the game made, and puts one back with Restore. The world it replaces goes to Recently deleted.
- Worlds are backed up by themselves the first time you play after an instance's mods change, since opening a world without a mod can lose what that mod added. The three latest worlds are backed up, the last three automatic backups of each are kept, and Settings can turn it off under Updates.
- After a crash, the crash window names the mods it points at, using the crash report and what's inside each mod. Each one can be turned off or put back to the version you had before, right there.
- When it isn't clear which mod crashes the game on the way in, Waymark Launcher can find it by itself. It starts the game out of sight in a copy without your worlds, tries different mods, and turns off the one that breaks it. Only on Windows for now.
- Share an instance as a pack file, with your settings and any mods that aren't on Modrinth or CurseForge. Export and Share can also put every mod inside the file, so nothing has to come from a store.
- Sending an instance to a friend warns you when it has custom mods, names them, and says your friend won't get them. A pack file can carry them.
- A pack file that brings mods Modrinth doesn't know shows a warning with their names before anything is installed.
- Updating a mod also installs any new mods it needs.
- A pack update that brings program files of its own asks you to look at them before anything runs, as installing a pack already did. So does joining a server that has a pack.

### Changed
- One thing at a time happens to an instance. Mods can't be switched, updated or removed while the game is running or starting, or during another change.
- Updates stay on finished versions. A mod is only offered a beta if the version you have is a beta too.
- When an update stops the game from starting, only the mods that broke it go back. The other updates stay, and the broken versions aren't offered again until a newer one is out.
- If the game didn't start before the update either, the update stays and you're told so.
- The Find a crash button is gone from the Mods tab, now that the crash window does the work.
- Installing a pack or a share code reuses files your other instances already have, tries a pack's other download links when one fails, and recognises mods from Modrinth that came inside the pack, so they can be updated.
- A share code installs everything in one go and as one waymark.
- An update is only undone after a check when the game's own log shows why it failed. A graphics driver problem or a missing reason no longer undoes it.
- Going back to a waymark also puts back the Minecraft and loader version the instance had then.
- Quitting from the tray saves and closes a server you're hosting first.
- Updating a hosted server after its Minecraft or loader version changed rebuilds it, and keeps its worlds, its configs and the mods you added.

### Fixed
- A mod dropped into the mods folder was missed by Send instance, Share and Export until you opened the instance's Mods tab.
- Buttons and details at the top of an instance's page stayed in English in every language.
- Updating a pack could delete a mod the pack still had, when the pack moved it between its own files and a store.
- An update that failed halfway could leave an instance with some mods changed. Everything is downloaded first now, and a failed pack update is put back.
- An interrupted Forge or NeoForge install stayed broken. It's done again the next time.
- A pack or import that failed could leave a half-made instance in the library.
- One damaged instance stopped the whole library from loading.
- A server added in the game or in Waymark Launcher could be lost when servers are shared between instances.
- Friends signed you out when the friends server had a problem or you were offline for a moment.
- Closing one hosted server could cut friends off from another.
- A crash could be explained with an old session's log.
- After a crash, a mod that another one only recommends could be reported as missing.
- Hardcore worlds from the newest Minecraft versions weren't shown as hardcore.
- A switch stayed where you pressed it when the change behind it failed.
- Saving an instance's settings twice could undo a change made somewhere else in between.
- Copying or moving an instance to a group forgot what you typed if you switched to another window.
- Pressing Play twice quickly showed an error.
- In a small window, the player count in the server list ran under the buttons.
- Pages for some mods and servers didn't open when they listed the same link or picture twice.

## 0.5.0 (24 November 2026)

Everything in 0.5.0-beta.1 below, and these.

### Added
- An instance's settings can show the full command Play runs, without starting the game, under Launching. In a terminal, `waymark command <instance>` prints the same. The access token and your user folder are left out.
- Make a cape from a picture, on the Skins page, and wear it in game in place of a cape you own. Capes you make stay in the cape list, so you can switch between them and the real one whenever you like. Only you see them: the game on your computer shows your picture, and other players still see the real cape. Pick the part of the picture that goes on the cape, the color of the edges, and whether the elytra gets the picture too, at up to 2048 × 1024. A cape can also be saved as a PNG.
- A cape can start from a link, including a GIF's page on Tenor or Giphy, or from a picture pasted with Ctrl+V.
- The 3D model on the Skins page can show a cape as an elytra.
- The Skins page marks the skin you're wearing, including one from your saved skins once you've worn it from there.
- Shared settings can start over from an instance you pick.
- Send instance offers to export a pack when the instance has files that aren't on Modrinth or CurseForge, since only a pack can carry them.

### Changed
- Shorter text throughout the app, and no explanations under messages that don't need them.
- The MCSR Ranked preset is gone. MCSR Ranked only starts from the launchers speedrun.com allows, so the instance it made couldn't start.
- The RSG and SSG presets say they're for practice, since speedrun.com doesn't accept runs made in Waymark Launcher.
- The friends server keeps sign-up addresses as a keyed hash that can't be reversed. Before, an IPv4 address could be recovered from its hash by trying every address.

### Fixed
- Checkboxes in mod, pack and shader lists sat on the edge of the row's highlight.

## 0.5.0-beta.1 (12 November 2026)

### Added
- Import from the Minecraft Launcher: worlds, mods and settings are copied, and its sign-in files never are.
- Imported instances keep their time played and when you last played them.
- The library shows instances your other launchers have that Waymark Launcher doesn't, with Import all.
- Presets: pick what you want to play (performance, PvP, shaders, quality of life, building, speedrunning practice or an adventure modpack) and get an instance with the newest build of each mod that fits. A first run offers them too.
- Speedrunning presets install the exact jars on speedrun.com's legal-mods list, checked against its SHA-512 hashes.

### Changed
- Settings and instance settings list their sections down the left, and themes are picked from swatches.
- Your face in the title bar opens your accounts.

### Fixed
- Instances from the Modrinth App show up for import again. The Modrinth App changed how it stores them.

## 0.4.3 (12 November 2026)

### Changed
- Minecraft 1.0 to 1.5.2 launch from Mojang's own files, as speedrun.com's rules require. LegacyFix is a setting, Run with LegacyFix, and instances you already had keep it on.
- Legacy Fabric instances use Mojang's LWJGL instead of Legacy Fabric's, which speedrun.com doesn't allow. Apple silicon Macs keep Legacy Fabric's, because Mojang's doesn't run there.

### Added
- [docs/SPEEDRUNNING.md](docs/SPEEDRUNNING.md), a list of everything Waymark Launcher adds when it starts the game.

## 0.4.2 (8 November 2026)

### Fixed
- Toolscreen's resize and zoom hotkeys work again on Fabric, Quilt, NeoForge and Ornithe instances. Toolscreen 1.4.5 turns them off when it can't tell the Minecraft version, and it read these instances as 0.0.0. Waymark Launcher now passes `-Dtoolscreen.minecraftVersion`, unless you set it yourself.

## 0.4.1 (5 November 2026)

### Added
- The message after installing, removing or updating something has an Undo button.

### Changed
- Stored mods are read-only, so editing a mod in one instance can't change it in others or in their waymarks.
- Imports copy files from other launchers instead of linking to them.
- A Java runtime's file list is checked against the hash Mojang publishes for it.

### Fixed
- Hosting no longer offers friends an address they can't reach when your router is behind another one.

## 0.4.0 (5 November 2026)

### Added
- Beta versions, for players who turn them on in Settings.
- Copy diagnostics in Settings, under Help, gathers what a support email needs, with folder names and sign-in tokens removed.
- After the launcher itself closes unexpectedly, it says so the next time it opens.
- Packs that carry their own program files ask you to look before you play.
- Import all, and an empty library that finds instances from other launchers.

### Changed
- Settings, lockfiles and waymarks are written all at once, so a crash or power cut can't leave half a file.
- Reclaim space keeps every file an instance or waymark still needs, and stops instead of guessing when an instance can't be read.
- Two changes to the same instance wait for each other.
- The check after an update waits for its undo before Play can start, only undoes an update when the game says why it failed, and never undoes your own changes.
- Errors say what went wrong in plain words, stay until closed, and keep the technical part under Copy details.
- Keyboard focus is visible everywhere, dialogs work from the keyboard, and the light theme has more contrast.

### Fixed
- CurseForge downloads, which CurseForge started refusing to apps that don't send their key.
- A damaged settings file no longer stops the game from starting.
- A server whose start script went missing keeps its world.
- Game logs no longer stop early on Windows set to another language.
- The snapshot setting.

## 0.3.7 (5 November 2026)

### Changed
- Waymark is now called Waymark Launcher. Updating keeps the same folder, data, sign-in and settings, and moves the Start menu shortcut to the new name.

### Fixed
- Server pages put the name and buttons below the banner instead of over it.
- A narrow window no longer cuts your name in the title bar down to one letter.

## 0.3.6 (4 November 2026)

### Added
- A server list of the Java servers their owners publish on Modrinth, with Join that sets up the right instance.
- Discord rich presence, off until you turn it on.
- Shared game settings between instances, off until you turn it on.

### Changed
- Instance settings open from the three-dot menu on an instance.

### Fixed
- Instance settings ignored going back to the default memory, clearing a Java path, and undoing a saved change.

## 0.3.5 (4 November 2026)

### Fixed
- Your skin didn't show, because Mojang's skin addresses use http and the app only loads https.
- Opening Skins repeatedly made Mojang answer 429 Too Many Requests. Answers are now reused for a few minutes.

## 0.3.4 (4 November 2026)

### Added
- The account button shows your skin's face.

### Fixed
- Your skin showed as Steve after a restart, because each start signed in again and Mojang sometimes refused. The verified session is now kept until it runs out.

## 0.3.3 (4 November 2026)

### Fixed
- Pre-launch commands that start with a quoted path, which Windows ran without their quotes.
- Saving instance settings overwrote changes another tool had made meanwhile. Only the fields you edited change now.

### Added
- Pre-launch commands get `INST_JAVA`, and Prism-style `$INST_*` names work on Windows.

## 0.3.2 (4 November 2026)

### Added
- Starter mods: a list of mods, resource packs and shaders that each new instance on a Minecraft version gets.

### Fixed
- Changing your skin or cape failed with 401 Unauthorized. A sign-in Mojang refused for coming too often was taken for being offline.

## 0.3.1 (3 November 2026)

### Changed
- Vanilla instances have resource packs and data packs again. Only Mods and Shaders stay hidden.

By this release, Mojang had approved Waymark for Minecraft sign-in, so the game could start.

## 0.3.0 (2 November 2026)

### Added
- 215 builds Mojang doesn't list, back to RubyDung from May 2009, from Omniarchive and BetaCraft, with BetaCraft's LegacyFix.
- On Windows, after updating mods or a pack, the game starts out of sight to check it still loads, and the update is undone if it doesn't.
- Let friends join a server you host.
- LiteLoader, Rift, Cleanroom, and Forge back to Minecraft 1.2.5.
- Technic packs in Discover.

### Changed
- Vanilla instances drop the Mods, Resource packs and Shaders tabs.

### Fixed
- Minecraft before 1.6 wrote to your real `.minecraft` folder.

## 0.2.0 (1 November 2026)

The first public version. Minecraft sign-in was still waiting for Mojang's approval, so the game couldn't start.

- A history of every instance, so a bad update can be undone.
- Discover across Modrinth, CurseForge, Feed The Beast and ATLauncher.
- Mods, resource packs, shaders and data packs.
- Worlds and servers, a skin library and screenshots.
- Pack export, share codes and hosting a server from your own computer.
- Friends, with an optional account that needs no email.
- Light, dark and custom themes, and six other languages.
- Updates that never interrupt a game.
