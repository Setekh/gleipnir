# Gleipnir for Unity

Makes Gleipnir Unity's script editor: double-clicking a script opens it in Gleipnir at its line,
and the solution and project files Gleipnir's C# language server reads are kept current as
scripts and packages change. See Gleipnir's `docs/UNITY.md`.

Install it from Package Manager, with Add package from git URL:

    https://github.com/primordial-forge/gleipnir.git?path=/unity/com.primordial.gleipnir

or from a clone, with Add package from disk, choosing this folder's `package.json`. Then choose
Gleipnir under Preferences (Settings on macOS), External Tools, External Script Editor.
