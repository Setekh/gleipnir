//! New projects: the kinds Gleipnir can start, their options, and writing one out.
//!
//! Files are written directly rather than by `cargo new` or `dotnet new`, so creating a project is
//! instant, works offline, and needs nothing but the chosen SDK's version, which detection has
//! usually read already. Tools only run where nothing else will do: `npm install`, and `git init`.

use crate::env::Env;
use crate::install::run;
use crate::sdk::{Sdk, read_version};
use crate::sdk_install::sdk_spec;
use anyhow::{Context as _, Result, anyhow, bail};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A kind of project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// The language package, whose SDK the project is built with. An empty project has none.
    pub package_id: Option<&'static str>,
    pub sdk_kind: Option<&'static str>,
    pub options: Vec<TemplateOption>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateOption {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: OptionKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionKind {
    /// One of several, as `(id, label)`. The first is the default.
    Choice(Vec<(&'static str, &'static str)>),
    /// On or off, with its default.
    Toggle(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionValue {
    Choice(String),
    Toggle(bool),
}

pub type Options = BTreeMap<String, OptionValue>;

/// Every kind of project, in the order they're offered.
pub fn templates() -> Vec<Template> {
    vec![
        Template {
            id: "rust",
            name: "Rust",
            description: "A Cargo package.",
            package_id: Some("rust"),
            sdk_kind: Some("rust"),
            options: vec![TemplateOption {
                id: "kind",
                label: "Type",
                kind: OptionKind::Choice(vec![("binary", "Binary"), ("library", "Library")]),
            }],
        },
        Template {
            id: "go",
            name: "Go",
            description: "A Go module with a main package.",
            package_id: Some("go"),
            sdk_kind: Some("go"),
            options: vec![],
        },
        Template {
            id: "typescript",
            name: "TypeScript",
            description: "A Node.js package written in TypeScript.",
            package_id: Some("typescript"),
            sdk_kind: Some("node"),
            options: vec![
                TemplateOption {
                    id: "vitest",
                    label: "Add vitest for tests",
                    kind: OptionKind::Toggle(true),
                },
                TemplateOption {
                    id: "npm_install",
                    label: "Run npm install",
                    kind: OptionKind::Toggle(true),
                },
            ],
        },
        Template {
            id: "csharp",
            name: "C# Console",
            description: "A .NET console application.",
            package_id: Some("csharp"),
            sdk_kind: Some("dotnet"),
            options: vec![],
        },
        Template {
            id: "odin",
            name: "Odin",
            description: "An Odin package with a main procedure.",
            package_id: Some("odin"),
            sdk_kind: Some("odin"),
            options: vec![],
        },
        Template {
            id: "empty",
            name: "Empty Project",
            description: "A folder, with nothing in it yet.",
            package_id: None,
            sdk_kind: None,
            options: vec![],
        },
    ]
}

pub fn template(id: &str) -> Option<Template> {
    templates().into_iter().find(|t| t.id == id)
}

impl Template {
    pub fn default_options(&self) -> Options {
        self.options
            .iter()
            .map(|option| {
                let value = match &option.kind {
                    OptionKind::Choice(choices) => {
                        OptionValue::Choice(choices.first().map_or("", |c| c.0).to_string())
                    }
                    OptionKind::Toggle(on) => OptionValue::Toggle(*on),
                };
                (option.id.to_string(), value)
            })
            .collect()
    }

    /// Why a name won't do for this kind of project, if it won't.
    pub fn check_name(&self, name: &str) -> Result<(), String> {
        check_folder_name(name)?;
        if self.id == "rust" {
            let mut chars = name.chars();
            let starts_well = chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
            if !starts_well || !chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(
                    "A Rust package's name starts with a letter and has only letters, digits, - and _"
                        .into(),
                );
            }
        }
        Ok(())
    }
}

/// Why a name won't do as a folder's, if it won't.
pub fn check_folder_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Enter a name for the project".into());
    }
    if name.trim() != name {
        return Err("The name can't start or end with a space".into());
    }
    if name.contains(['/', '\\', '\0']) {
        return Err("The name can't contain / or \\".into());
    }
    if name.starts_with('.') {
        return Err("A name starting with . would make a hidden folder".into());
    }
    if name.len() > 255 {
        return Err("The name is too long for a folder".into());
    }
    Ok(())
}

/// Why a project can't be created at a path, if it can't: it's somewhere already in use.
pub fn check_target(path: &Path) -> Result<(), String> {
    match fs::metadata(path) {
        Err(_) => Ok(()),
        Ok(meta) if !meta.is_dir() => Err(format!("There's already a file at {}", path.display())),
        Ok(_) => match fs::read_dir(path).map(|mut entries| entries.next().is_none()) {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("{} already exists and isn't empty", path.display())),
            Err(error) => Err(format!("Can't read {}: {error}", path.display())),
        },
    }
}

/// Everything needed to create a project.
#[derive(Clone, Debug)]
pub struct ProjectRequest {
    pub template: Template,
    pub name: String,
    /// The folder the project's folder goes in.
    pub location: PathBuf,
    pub options: Options,
    /// The SDK to build with, which the template needs if it names a kind.
    pub sdk: Option<Sdk>,
    pub git: bool,
    /// The environment tools run in, before the SDK's is applied.
    pub env: Env,
}

impl ProjectRequest {
    pub fn path(&self) -> PathBuf {
        self.location.join(&self.name)
    }

    fn toggle(&self, id: &str) -> bool {
        match self.options.get(id) {
            Some(OptionValue::Toggle(on)) => *on,
            _ => self.template.default_options().get(id) == Some(&OptionValue::Toggle(true)),
        }
    }

    fn choice(&self, id: &str) -> String {
        match self.options.get(id) {
            Some(OptionValue::Choice(value)) => value.clone(),
            _ => match self.template.default_options().remove(id) {
                Some(OptionValue::Choice(value)) => value,
                _ => String::new(),
            },
        }
    }

    /// The SDK's version, as detection read it, or by asking it now.
    fn sdk_version(&self) -> Option<String> {
        let sdk = self.sdk.as_ref()?;
        sdk.version
            .clone()
            .or_else(|| read_version(&sdk_spec(&sdk.kind)?, &sdk.root))
    }

    /// The environment with the SDK's applied, for running its tools.
    fn sdk_env(&self) -> Env {
        match (&self.sdk, self.sdk.as_ref().and_then(|s| sdk_spec(&s.kind))) {
            (Some(sdk), Some(spec)) => sdk.env(&spec, &self.env),
            _ => self.env.clone(),
        }
    }
}

/// A project that was created, and what went wrong on the way that didn't stop it, like
/// `npm install` failing offline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created {
    pub root: PathBuf,
    pub warnings: Vec<String>,
}

/// Creates the project's folder and files, then runs what it needs. A folder that's already there
/// must be empty. If writing the files fails, a folder this made is removed again.
pub fn generate(request: &ProjectRequest, progress: &dyn Fn(&str)) -> Result<Created> {
    request
        .template
        .check_name(&request.name)
        .map_err(|e| anyhow!(e))?;
    let root = request.path();
    check_target(&root).map_err(|e| anyhow!(e))?;
    if let Some(kind) = request.template.sdk_kind
        && request.sdk.as_ref().is_none_or(|s| s.kind != kind)
    {
        bail!("a {} project needs a {kind} SDK", request.template.name);
    }
    let files = project_files(request)?;
    let existed = root.exists();
    progress("Writing the project's files…");
    if let Err(error) = write_files(&root, &files) {
        if !existed {
            fs::remove_dir_all(&root).ok();
        }
        return Err(error);
    }
    let mut warnings = Vec::new();
    if request.template.id == "typescript" && request.toggle("npm_install") {
        progress("Running npm install…");
        if let Err(error) = npm_install(&root, &request.sdk_env()) {
            warnings.push(format!("npm install didn't finish: {error:#}"));
        }
    }
    if request.git {
        progress("Creating a Git repository…");
        if let Err(error) = git_init(&root, &request.env) {
            warnings.push(format!("Couldn't create a Git repository: {error:#}"));
        }
    }
    Ok(Created { root, warnings })
}

fn write_files(root: &Path, files: &[(String, String)]) -> Result<()> {
    fs::create_dir_all(root).with_context(|| format!("couldn't create {}", root.display()))?;
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, contents).with_context(|| format!("couldn't write {}", path.display()))?;
    }
    Ok(())
}

/// The files a project starts with, as paths relative to its folder and their contents.
pub fn project_files(request: &ProjectRequest) -> Result<Vec<(String, String)>> {
    let name = request.name.as_str();
    let mut files = match request.template.id {
        "rust" => rust_files(name, &request.choice("kind"), request.sdk_version()),
        "go" => go_files(name, request.sdk_version())?,
        "typescript" => typescript_files(name, request.toggle("vitest"), request.sdk_version()),
        "csharp" => csharp_files(name, request.sdk_version())?,
        "odin" => odin_files(),
        "empty" => Vec::new(),
        other => bail!("there's no kind of project called {other}"),
    };
    if request.git {
        files.push((".gitignore".into(), gitignore(request.template.id, name)));
    }
    Ok(files)
}

/// The leading numbers of a version: `1.85.0` gives `[1, 85, 0]`.
fn version_numbers(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect()
}

fn rust_files(name: &str, kind: &str, cargo_version: Option<String>) -> Vec<(String, String)> {
    // Edition 2024 came with Rust 1.85. An unknown version gets the edition every Rust has.
    let numbers = version_numbers(cargo_version.as_deref().unwrap_or(""));
    let edition = if numbers.len() >= 2 && (numbers[0], numbers[1]) >= (1, 85) {
        "2024"
    } else {
        "2021"
    };
    let manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"{edition}\"\n\n[dependencies]\n"
    );
    let source = if kind == "library" {
        (
            "src/lib.rs".to_string(),
            "pub fn add(left: u64, right: u64) -> u64 {\n    left + right\n}\n\n\
             #[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn it_works() {\n        \
             assert_eq!(add(2, 2), 4);\n    }\n}\n"
                .to_string(),
        )
    } else {
        (
            "src/main.rs".to_string(),
            "fn main() {\n    println!(\"Hello, world!\");\n}\n".to_string(),
        )
    };
    vec![("Cargo.toml".into(), manifest), source]
}

/// A name with anything a module path or package name can't have replaced by `-`.
fn slug(name: &str, lowercase: bool) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                if lowercase { c.to_ascii_lowercase() } else { c }
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches(['-', '.', '_']).to_string();
    if slug.is_empty() { "app".into() } else { slug }
}

fn go_files(name: &str, go_version: Option<String>) -> Result<Vec<(String, String)>> {
    let version = go_version.ok_or_else(|| anyhow!("couldn't read the Go SDK's version"))?;
    // Since Go 1.21 the go line names a full release; before, only the language version.
    let numbers = version_numbers(&version);
    let directive = match numbers.as_slice() {
        [1, minor, ..] if *minor < 21 => format!("1.{minor}"),
        [major, minor, patch, ..] => format!("{major}.{minor}.{patch}"),
        [major, minor] => format!("{major}.{minor}.0"),
        _ => bail!("couldn't make sense of Go's version {version}"),
    };
    Ok(vec![
        (
            "go.mod".into(),
            format!("module {}\n\ngo {directive}\n", slug(name, false)),
        ),
        (
            "main.go".into(),
            "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"Hello, world!\")\n}\n"
                .into(),
        ),
    ])
}

/// TypeScript is held at 6 here, as the language server is: TypeScript 7 has no tsserver, and
/// the server prefers the project's own copy.
const TYPESCRIPT_RANGE: &str = "^6.0.3";
const VITEST_RANGE: &str = "^5.1.0";

fn typescript_files(
    name: &str,
    vitest: bool,
    node_version: Option<String>,
) -> Vec<(String, String)> {
    // Node's types match the Node it runs on.
    let node_major = version_numbers(node_version.as_deref().unwrap_or(""))
        .first()
        .copied()
        .unwrap_or(24);
    let mut scripts = vec![
        ("build", "tsc".to_string()),
        ("start", "node dist/index.js".to_string()),
    ];
    let mut dev_dependencies = vec![
        ("@types/node", format!("^{node_major}.0.0")),
        ("typescript", TYPESCRIPT_RANGE.to_string()),
    ];
    if vitest {
        scripts.push(("test", "vitest".to_string()));
        dev_dependencies.push(("vitest", VITEST_RANGE.to_string()));
    }
    let entries = |pairs: &[(&str, String)]| {
        pairs
            .iter()
            .map(|(k, v)| format!("    \"{k}\": \"{v}\""))
            .collect::<Vec<_>>()
            .join(",\n")
    };
    let package_json = format!(
        "{{\n  \"name\": \"{}\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \"type\": \"module\",\n  \
         \"scripts\": {{\n{}\n  }},\n  \"devDependencies\": {{\n{}\n  }}\n}}\n",
        slug(name, true),
        entries(&scripts),
        entries(&dev_dependencies)
    );
    let tsconfig = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
    "rootDir": "src",
    "outDir": "dist",
    "strict": true,
    "esModuleInterop": true,
    "skipLibCheck": true,
    "types": ["node"]
  },
  "include": ["src"]
}
"#;
    let mut files = vec![
        ("package.json".to_string(), package_json),
        ("tsconfig.json".to_string(), tsconfig.to_string()),
        (
            "src/greet.ts".to_string(),
            "export function greet(name: string): string {\n  return `Hello, ${name}!`;\n}\n"
                .to_string(),
        ),
        (
            "src/index.ts".to_string(),
            "import { greet } from \"./greet.js\";\n\nconsole.log(greet(\"world\"));\n".to_string(),
        ),
    ];
    if vitest {
        files.push((
            "src/greet.test.ts".to_string(),
            "import { describe, expect, it } from \"vitest\";\nimport { greet } from \"./greet.js\";\n\n\
             describe(\"greet\", () => {\n  it(\"greets by name\", () => {\n    \
             expect(greet(\"world\")).toBe(\"Hello, world!\");\n  });\n});\n"
                .to_string(),
        ));
    }
    files
}

/// A C# identifier from a name, for the root namespace: `my app` gives `my_app`.
fn csharp_identifier(name: &str) -> String {
    let identifier: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if identifier.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{identifier}")
    } else {
        identifier
    }
}

fn csharp_files(name: &str, dotnet_version: Option<String>) -> Result<Vec<(String, String)>> {
    let version = dotnet_version.ok_or_else(|| anyhow!("couldn't read the .NET SDK's version"))?;
    // The SDK targets the framework of its own major version: SDK 10.0.404 makes net10.0.
    let major = version_numbers(&version)
        .first()
        .copied()
        .ok_or_else(|| anyhow!("couldn't make sense of .NET's version {version}"))?;
    let project = format!(
        "<Project Sdk=\"Microsoft.NET.Sdk\">\n\n  <PropertyGroup>\n    <OutputType>Exe</OutputType>\n    \
         <TargetFramework>net{major}.0</TargetFramework>\n    <RootNamespace>{}</RootNamespace>\n    \
         <ImplicitUsings>enable</ImplicitUsings>\n    <Nullable>enable</Nullable>\n  </PropertyGroup>\n\n</Project>\n",
        csharp_identifier(name)
    );
    Ok(vec![
        (format!("{name}.csproj"), project),
        (
            "Program.cs".into(),
            "Console.WriteLine(\"Hello, World!\");\n".into(),
        ),
    ])
}

fn odin_files() -> Vec<(String, String)> {
    vec![(
        "main.odin".into(),
        "package main\n\nimport \"core:fmt\"\n\nmain :: proc() {\n\tfmt.println(\"Hello, world!\")\n}\n"
            .into(),
    )]
}

/// What each kind of project's build leaves that shouldn't be committed.
fn gitignore(template_id: &str, name: &str) -> String {
    let lines: Vec<String> = match template_id {
        "rust" => vec!["/target".into()],
        "go" => vec![
            format!("/{}", slug(name, false)),
            "*.test".into(),
            "*.out".into(),
        ],
        "typescript" => vec!["node_modules/".into(), "dist/".into(), "coverage/".into()],
        "csharp" => vec!["bin/".into(), "obj/".into(), "*.user".into(), ".vs/".into()],
        // Odin names the program after its folder, with `.bin` on Linux.
        "odin" => vec![format!("/{name}"), format!("/{name}.bin"), "*.dSYM/".into()],
        _ => Vec::new(),
    };
    let mut text = String::new();
    for line in lines.iter().map(String::as_str).chain([".DS_Store"]) {
        text.push_str(line);
        text.push('\n');
    }
    text
}

fn npm_install(root: &Path, env: &Env) -> Result<()> {
    let npm = env
        .which("npm")
        .ok_or_else(|| anyhow!("npm isn't in the Node.js SDK"))?;
    let mut command = Command::new(npm);
    command
        .args(["install", "--no-fund", "--no-audit"])
        .current_dir(root);
    env.apply(&mut command);
    run(&mut command, "npm install")
}

/// A repository with nothing committed, as IntelliJ makes: the first commit is the person's.
fn git_init(root: &Path, env: &Env) -> Result<()> {
    let git = env
        .which("git")
        .ok_or_else(|| anyhow!("git isn't installed"))?;
    let mut command = Command::new(git);
    command.arg("init").arg("--quiet").current_dir(root);
    env.apply(&mut command);
    run(&mut command, "git init")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk::SdkSource;

    fn sdk(kind: &str, version: &str) -> Sdk {
        Sdk {
            kind: kind.into(),
            root: "/nonexistent".into(),
            version: Some(version.into()),
            source: SdkSource::Known,
        }
    }

    fn request(template_id: &str, location: &Path, sdk: Option<Sdk>) -> ProjectRequest {
        let template = template(template_id).unwrap();
        ProjectRequest {
            options: template.default_options(),
            template,
            name: "hello".into(),
            location: location.to_path_buf(),
            sdk,
            git: false,
            env: Env::from_pairs([("PATH", "/nonexistent")]),
        }
    }

    fn read(root: &Path, file: &str) -> String {
        fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    }

    fn listing(root: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    found.push(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn every_template_names_a_package_with_its_sdk() {
        for template in templates() {
            let (Some(package), Some(kind)) = (template.package_id, template.sdk_kind) else {
                assert_eq!(template.id, "empty");
                continue;
            };
            let package = crate::registry().package(package).expect(package);
            assert_eq!(
                package.manifest.sdk.as_ref().map(|s| s.kind.as_str()),
                Some(kind)
            );
        }
    }

    #[test]
    fn names_that_wont_do_say_why() {
        let rust = template("rust").unwrap();
        let empty = template("empty").unwrap();
        assert!(empty.check_name("My Project").is_ok());
        assert!(empty.check_name("").unwrap_err().contains("Enter a name"));
        assert!(empty.check_name(" x").is_err());
        assert!(empty.check_name("a/b").is_err());
        assert!(empty.check_name("..").is_err());
        assert!(rust.check_name("my-crate_2").is_ok());
        assert!(rust.check_name("My Project").unwrap_err().contains("Rust"));
        assert!(rust.check_name("2fast").is_err());
    }

    #[test]
    fn a_target_must_be_new_or_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_target(&dir.path().join("new")).is_ok());
        assert!(check_target(dir.path()).is_ok(), "empty");
        fs::write(dir.path().join("file"), "x").unwrap();
        assert!(
            check_target(dir.path())
                .unwrap_err()
                .contains("isn't empty")
        );
        assert!(
            check_target(&dir.path().join("file"))
                .unwrap_err()
                .contains("file")
        );
    }

    #[test]
    fn a_rust_binary_and_library() {
        let dir = tempfile::tempdir().unwrap();
        let created = generate(
            &request("rust", dir.path(), Some(sdk("rust", "1.91.0"))),
            &|_| {},
        )
        .unwrap();
        assert_eq!(created.root, dir.path().join("hello"));
        assert!(created.warnings.is_empty());
        assert_eq!(listing(&created.root), ["Cargo.toml", "src/main.rs"]);
        let manifest = read(&created.root, "Cargo.toml");
        assert!(manifest.contains("name = \"hello\""), "{manifest}");
        assert!(manifest.contains("edition = \"2024\""), "{manifest}");

        let mut library = request("rust", dir.path(), Some(sdk("rust", "1.80.1")));
        library.name = "lib_one".into();
        library
            .options
            .insert("kind".into(), OptionValue::Choice("library".into()));
        let created = generate(&library, &|_| {}).unwrap();
        assert_eq!(listing(&created.root), ["Cargo.toml", "src/lib.rs"]);
        assert!(read(&created.root, "Cargo.toml").contains("edition = \"2021\""));
        assert!(read(&created.root, "src/lib.rs").contains("#[test]"));
    }

    #[test]
    fn a_go_module_follows_its_sdks_version() {
        let dir = tempfile::tempdir().unwrap();
        let created = generate(
            &request("go", dir.path(), Some(sdk("go", "1.27.4"))),
            &|_| {},
        )
        .unwrap();
        assert_eq!(listing(&created.root), ["go.mod", "main.go"]);
        assert_eq!(read(&created.root, "go.mod"), "module hello\n\ngo 1.27.4\n");
        let files = go_files("my app", Some("1.20.3".into())).unwrap();
        assert_eq!(files[0].1, "module my-app\n\ngo 1.20\n");
    }

    #[test]
    fn a_typescript_package_with_and_without_vitest() {
        let dir = tempfile::tempdir().unwrap();
        let mut ts = request("typescript", dir.path(), Some(sdk("node", "24.23.0")));
        ts.name = "My App".into();
        ts.options
            .insert("npm_install".into(), OptionValue::Toggle(false));
        let created = generate(&ts, &|_| {}).unwrap();
        assert_eq!(
            listing(&created.root),
            [
                "package.json",
                "src/greet.test.ts",
                "src/greet.ts",
                "src/index.ts",
                "tsconfig.json"
            ]
        );
        let package: serde_json::Value =
            serde_json::from_str(&read(&created.root, "package.json")).unwrap();
        assert_eq!(package["name"], "my-app");
        assert_eq!(package["scripts"]["test"], "vitest");
        assert_eq!(package["devDependencies"]["@types/node"], "^24.0.0");
        assert_eq!(package["devDependencies"]["typescript"], TYPESCRIPT_RANGE);
        serde_json::from_str::<serde_json::Value>(&read(&created.root, "tsconfig.json")).unwrap();

        ts.name = "plain".into();
        ts.options
            .insert("vitest".into(), OptionValue::Toggle(false));
        let created = generate(&ts, &|_| {}).unwrap();
        let package: serde_json::Value =
            serde_json::from_str(&read(&created.root, "package.json")).unwrap();
        assert!(package["devDependencies"].get("vitest").is_none());
        assert!(!created.root.join("src/greet.test.ts").exists());
    }

    #[test]
    fn npm_install_failing_is_a_warning_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        // No npm on this PATH, as with a Node.js SDK that's broken.
        let ts = request("typescript", dir.path(), Some(sdk("node", "24.0.0")));
        let messages = std::cell::RefCell::new(Vec::new());
        let created = generate(&ts, &|m| messages.borrow_mut().push(m.to_string())).unwrap();
        assert!(created.root.join("package.json").exists());
        assert_eq!(created.warnings.len(), 1, "{:?}", created.warnings);
        assert!(created.warnings[0].contains("npm"));
        assert!(messages.borrow().iter().any(|m| m.contains("npm install")));
    }

    #[test]
    fn a_csharp_console_targets_its_sdks_framework() {
        let dir = tempfile::tempdir().unwrap();
        let mut cs = request("csharp", dir.path(), Some(sdk("dotnet", "10.0.404")));
        cs.name = "1 Tool".into();
        let created = generate(&cs, &|_| {}).unwrap();
        assert_eq!(listing(&created.root), ["1 Tool.csproj", "Program.cs"]);
        let project = read(&created.root, "1 Tool.csproj");
        assert!(
            project.contains("<TargetFramework>net10.0</TargetFramework>"),
            "{project}"
        );
        assert!(project.contains("<RootNamespace>_1_Tool</RootNamespace>"));
    }

    #[test]
    fn an_odin_package_and_an_empty_project() {
        let dir = tempfile::tempdir().unwrap();
        let created = generate(
            &request("odin", dir.path(), Some(sdk("odin", "dev-2026-12"))),
            &|_| {},
        )
        .unwrap();
        assert_eq!(listing(&created.root), ["main.odin"]);
        assert!(read(&created.root, "main.odin").contains("main :: proc()"));

        let mut empty = request("empty", dir.path(), None);
        empty.name = "nothing".into();
        let created = generate(&empty, &|_| {}).unwrap();
        assert!(created.root.is_dir());
        assert!(listing(&created.root).is_empty());
    }

    #[test]
    fn a_template_needing_an_sdk_refuses_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let error = generate(&request("go", dir.path(), None), &|_| {}).unwrap_err();
        assert!(error.to_string().contains("go SDK"), "{error}");
        let error = generate(
            &request("go", dir.path(), Some(sdk("rust", "1.0.0"))),
            &|_| {},
        )
        .unwrap_err();
        assert!(error.to_string().contains("go SDK"), "{error}");
        assert!(!dir.path().join("hello").exists());
    }

    #[test]
    fn a_folder_in_use_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("hello")).unwrap();
        fs::write(dir.path().join("hello/keep"), "mine").unwrap();
        let error = generate(&request("empty", dir.path(), None), &|_| {}).unwrap_err();
        assert!(error.to_string().contains("isn't empty"), "{error}");
        assert_eq!(read(&dir.path().join("hello"), "keep"), "mine");
    }

    #[test]
    fn git_makes_a_repository_with_an_ignore_file_and_no_commit() {
        let dir = tempfile::tempdir().unwrap();
        let mut rust = request("rust", dir.path(), Some(sdk("rust", "1.91.0")));
        rust.git = true;
        rust.env = Env::from_process();
        let created = generate(&rust, &|_| {}).unwrap();
        assert_eq!(read(&created.root, ".gitignore"), "/target\n.DS_Store\n");
        if rust.env.which("git").is_none() {
            assert!(created.warnings[0].contains("git"));
            return;
        }
        assert!(created.warnings.is_empty(), "{:?}", created.warnings);
        assert!(created.root.join(".git").is_dir());
        let log = Command::new("git")
            .args(["rev-parse", "--verify", "HEAD"])
            .current_dir(&created.root)
            .output()
            .unwrap();
        assert!(!log.status.success(), "nothing is committed");
    }

    #[test]
    fn each_language_ignores_its_build_output() {
        assert!(gitignore("go", "my app").starts_with("/my-app\n"));
        assert!(gitignore("typescript", "x").contains("node_modules/"));
        assert!(gitignore("csharp", "x").contains("obj/"));
        assert!(gitignore("odin", "game").contains("/game.bin"));
        assert_eq!(gitignore("empty", "x"), ".DS_Store\n");
    }
}
