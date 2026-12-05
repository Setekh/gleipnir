# Unity

A folder with `ProjectSettings/ProjectVersion.txt` beside `Assets` is a Unity project. A file in one
opens with the Unity project as its project, even when that's a folder inside a larger repository,
because Unity writes the project's solution there.

## What Gleipnir does in one

- **C#** with csharp-ls, on the solution Unity writes: completion, documentation, navigation,
  usages, rename, quick fixes and problems, as for the other languages.
- **`.meta` files go with their assets.** Unity knows each asset and folder by the GUID in its
  `.meta` file, which scenes and prefabs refer to. Renaming, moving or deleting from the project
  tree does the same to the `.meta`, as Unity's own editor does, so nothing loses its references.
  Deleting moves both to the Trash, so putting both back restores the asset as it was.
- **What Unity makes is out of the way**: `.meta` files aren't shown, and `Library`, `Temp`,
  `Logs`, `obj`, `UserSettings` and `MemoryCaptures` count as ignored, dimmed in the tree and left
  out of search and file watching, even if the project's `.gitignore` doesn't list them.
- **Unity's other text files**: UI Toolkit's style sheets (`.uss`) as CSS, its layouts (`.uxml`)
  highlighted as HTML, and assembly definitions (`.asmdef`, `.asmref`) and input actions
  (`.inputactions`) as JSON.

## Setting up

You need the .NET SDK (8 or later), which csharp-ls and the Unity debugger run on. Gleipnir finds
it on `PATH` or where its installers put it, and installs csharp-ls itself, from Languages & SDKs,
if it isn't already.

**Gleipnir's Unity package** makes Gleipnir an editor Unity knows. Add it from Package Manager,
with Add package from git URL:

    https://github.com/primordial-forge/gleipnir.git?path=/unity/com.primordial.gleipnir

Then in Preferences (Settings on macOS), External Tools, choose Gleipnir as the External Script
Editor, or Browse… to the `gleipnir` binary if it isn't listed. Double-clicking a script then shows
it at its line in the Gleipnir window that has the project open, and brings that window to the
front; with none open, a new one starts. The same works from a terminal:
`gleipnir Assets/Scripts/Player.cs:42`.

**The solution.** csharp-ls reads the `.sln` and `.csproj` files at the project's root. With the
package, Unity rewrites them whenever scripts, assemblies or packages change, with its Visual
Studio package's generator; the package also has a Regenerate project files button in External
Tools. A project with no solution yet can have one written from Gleipnir: opening a C# file offers
it, and Write Unity Project Files (in Find Action) does it any time. That runs the project's
Unity, found where Unity Hub installs it, in batch mode, which takes about twenty seconds and only
works while Unity doesn't have the project open. It needs Gleipnir's package or the Rider Editor
package in the project, as Unity's own packages offer no way to do it from outside.

Without the package, Unity still opens scripts in Gleipnir if the External Script Editor is the
`gleipnir` binary with these External Script Editor Args, but it won't keep the solution current:

    "$(File)" --line $(Line) --column $(Column)

## Debugging

**Unity Editor** is a run configuration in any Unity project. Debugging it attaches to the Unity
editor that has the project open, with DotRush's Mono debugger, which Gleipnir installs; Unity
must be in Debug mode, the bug icon at the bottom right of its window. Breakpoints in scripts then
stop play mode or editor code there, with the variables, watches and stepping as for the other
languages.

Plain .NET programs and test projects outside Unity run from their `.csproj`, and programs debug
with netcoredbg. A test project's tests run as a whole, without the results tree yet.

## Not yet

- Debugging Unity players, standalone or on a device; only the editor.
- Debugging .NET tests, and their results by test.
- Unity's scene, prefab and asset files, which are YAML, aren't highlighted.
