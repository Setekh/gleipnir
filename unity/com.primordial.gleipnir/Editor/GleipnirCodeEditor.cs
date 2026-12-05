// Gleipnir as Unity's external script editor.
//
// Unity asks the chosen editor to open scripts, and tells it when scripts change so it can keep the
// solution current. Gleipnir's C# language server, csharp-ls, reads that solution, so this writes it
// with the Visual Studio package's generator, which every Unity 6 project has, or Rider's if that's
// all there is. Opening a script starts `gleipnir <file> --line N --column M`, which hands the file
// to the Gleipnir window that already has the project open, or starts one.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using Unity.CodeEditor;
using UnityEditor;
using UnityEngine;
using Debug = UnityEngine.Debug;

namespace Gleipnir.Editor
{
    [InitializeOnLoad]
    public class GleipnirCodeEditor : IExternalCodeEditor
    {
        const string Name = "Gleipnir";

        /// Files that open in Gleipnir. Others, like images, go to whatever the system opens them with.
        static readonly HashSet<string> TextExtensions = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            ".cs", ".csx", ".shader", ".cginc", ".hlsl", ".compute", ".glsl", ".uss", ".uxml", ".json",
            ".asmdef", ".asmref", ".inputactions", ".md", ".txt", ".xml", ".yaml", ".yml",
        };

        static GleipnirCodeEditor()
        {
            CodeEditor.Register(new GleipnirCodeEditor());
        }

        public CodeEditor.Installation[] Installations =>
            Discover().Select(path => new CodeEditor.Installation { Name = Name, Path = path }).ToArray();

        public bool TryGetInstallationForPath(string editorPath, out CodeEditor.Installation installation)
        {
            if (IsGleipnir(editorPath))
            {
                installation = new CodeEditor.Installation { Name = Name, Path = editorPath };
                return true;
            }
            installation = default;
            return false;
        }

        public void Initialize(string editorInstallationPath)
        {
        }

        public void OnGUI()
        {
            EditorGUILayout.HelpBox(
                "Gleipnir's C# language server reads the solution and project files at the project's root. " +
                "They're written as scripts and packages change.",
                MessageType.None);
            if (GUILayout.Button("Regenerate project files", GUILayout.Width(200)))
            {
                SyncAll();
            }
        }

        public void SyncIfNeeded(string[] addedFiles, string[] deletedFiles, string[] movedFiles, string[] movedFromFiles,
            string[] importedFiles)
        {
            var changed = addedFiles.Union(deletedFiles).Union(movedFiles).Union(movedFromFiles).ToArray();
            var generator = Generator();
            if (generator != null)
            {
                generator.SyncIfNeeded(changed, importedFiles);
            }
            else if (!SolutionExists())
            {
                SyncSolution();
            }
        }

        public void SyncAll()
        {
            AssetDatabase.Refresh();
            SyncSolution();
        }

        public bool OpenProject(string filePath = "", int line = -1, int column = -1)
        {
            var editor = CodeEditor.CurrentEditorInstallation;
            if (!IsGleipnir(editor))
            {
                return false;
            }
            if (!string.IsNullOrEmpty(filePath) && !TextExtensions.Contains(Path.GetExtension(filePath)))
            {
                return false;
            }
            if (!SolutionExists())
            {
                SyncSolution();
            }
            var arguments = string.IsNullOrEmpty(filePath)
                ? Quote(ProjectRoot())
                : Quote(Path.GetFullPath(filePath));
            if (!string.IsNullOrEmpty(filePath) && line > 0)
            {
                arguments += $" --line {line}";
                if (column > 0)
                {
                    arguments += $" --column {column}";
                }
            }
            try
            {
                Process.Start(new ProcessStartInfo(editor, arguments) { UseShellExecute = false });
                return true;
            }
            catch (Exception error)
            {
                Debug.LogError($"Gleipnir couldn't be started at {editor}: {error.Message}");
                return false;
            }
        }

        /// Writes the solution and project files. Gleipnir runs this with Unity in batch mode, as
        /// `-executeMethod Gleipnir.Editor.GleipnirCodeEditor.SyncSolution`, for a project that has none.
        public static void SyncSolution()
        {
            var generator = Generator();
            if (generator != null)
            {
                generator.Sync();
                return;
            }
            var rider = Type.GetType("Packages.Rider.Editor.RiderScriptEditor, Unity.Rider.Editor");
            var sync = rider?.GetMethod("SyncSolution", BindingFlags.Public | BindingFlags.Static);
            if (sync != null)
            {
                sync.Invoke(null, null);
                return;
            }
            Debug.LogError(
                "Gleipnir can't write the project's solution: it needs the Visual Studio Editor package " +
                "(com.unity.ide.visualstudio) or the Rider Editor package (com.unity.ide.rider).");
        }

        /// The Visual Studio package's generator for the classic project format, which it uses for
        /// Visual Studio itself. It isn't public, so it's found by name; a version that renames it
        /// falls back to Rider's.
        static GeneratorProxy Generator()
        {
            var type = Type.GetType(
                "Microsoft.Unity.VisualStudio.Editor.LegacyStyleProjectGeneration, Unity.VisualStudio.Editor");
            if (type == null)
            {
                return null;
            }
            try
            {
                return new GeneratorProxy(Activator.CreateInstance(type, nonPublic: true));
            }
            catch (Exception)
            {
                return null;
            }
        }

        /// The generator, through its public interface's methods.
        sealed class GeneratorProxy
        {
            readonly object generator;
            readonly MethodInfo sync;
            readonly MethodInfo syncIfNeeded;

            public GeneratorProxy(object generator)
            {
                this.generator = generator;
                var type = generator.GetType();
                sync = type.GetMethod("Sync", Type.EmptyTypes);
                syncIfNeeded = type.GetMethod("SyncIfNeeded",
                    new[] { typeof(IEnumerable<string>), typeof(IEnumerable<string>) });
            }

            public void Sync() => sync?.Invoke(generator, null);

            public void SyncIfNeeded(IEnumerable<string> affected, IEnumerable<string> reimported) =>
                syncIfNeeded?.Invoke(generator, new object[] { affected, reimported });
        }

        static string ProjectRoot() => Directory.GetParent(Application.dataPath).FullName;

        static bool SolutionExists() =>
            Directory.EnumerateFiles(ProjectRoot(), "*.sln").Any() ||
            Directory.EnumerateFiles(ProjectRoot(), "*.slnx").Any();

        static bool IsGleipnir(string path)
        {
            if (string.IsNullOrEmpty(path))
            {
                return false;
            }
            var name = Path.GetFileName(path.TrimEnd('/'));
            return name.Equals("gleipnir", StringComparison.OrdinalIgnoreCase) ||
                   name.Equals("gleipnir.exe", StringComparison.OrdinalIgnoreCase) ||
                   name.Equals("Gleipnir.app", StringComparison.OrdinalIgnoreCase);
        }

        /// Where Gleipnir may be: `GLEIPNIR` names it, then `PATH`, then the usual places.
        static IEnumerable<string> Discover()
        {
            var found = new List<string>();
            var named = Environment.GetEnvironmentVariable("GLEIPNIR");
            if (!string.IsNullOrEmpty(named))
            {
                found.Add(named);
            }
            var path = Environment.GetEnvironmentVariable("PATH") ?? "";
            found.AddRange(path.Split(Path.PathSeparator).Where(d => d.Length > 0).Select(d => Path.Combine(d, "gleipnir")));
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            found.Add(Path.Combine(home, ".local/bin/gleipnir"));
            found.Add(Path.Combine(home, ".cargo/bin/gleipnir"));
            found.Add("/usr/local/bin/gleipnir");
            found.Add("/usr/bin/gleipnir");
            found.Add("/Applications/Gleipnir.app/Contents/MacOS/gleipnir");
            return found.Where(File.Exists).Distinct();
        }

        static string Quote(string path) => "\"" + path.Replace("\"", "\\\"") + "\"";
    }
}
