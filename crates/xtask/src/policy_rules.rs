use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use proc_macro2::{Span, TokenTree};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::rules::RuleReport;

pub fn all(root: &Path) -> Vec<RuleReport> {
    match repository_files(root) {
        Ok(files) => vec![
            no_plan_archives(&files),
            repository_toolchain(root, &files),
            crate::copy_policy::check(root, &files),
            rust_source_policy(root, &files),
        ],
        Err(error) => vec![RuleReport::applied("repository-policy", 0, vec![error])],
    }
}

fn repository_files(root: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot inventory repository files: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot inventory repository files: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let paths = std::str::from_utf8(&output.stdout)
        .map_err(|error| format!("repository filename is not UTF-8: {error}"))?;
    Ok(paths
        .split('\0')
        .filter(|path| !path.is_empty() && root.join(path).symlink_metadata().is_ok())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

fn no_plan_archives(files: &[String]) -> RuleReport {
    let findings = files
        .iter()
        .filter(|file| {
            let mut components = file.split('/').collect::<Vec<_>>();
            components.pop();
            components.iter().any(|part| {
                matches!(
                    part.to_ascii_lowercase().as_str(),
                    "plan" | "plans" | "archive" | "archives" | ".plans" | ".archive" | ".archives"
                )
            })
        })
        .map(|file| format!("{file}: tracked plan/archive directories are forbidden; use the issue tracker and git history"))
        .collect();
    RuleReport::applied("no-plan-archives", files.len(), findings)
}

fn repository_toolchain(root: &Path, files: &[String]) -> RuleReport {
    let mut findings = Vec::new();
    let manifest = root.join("package.json");
    if files.iter().any(|path| path == "package.json") {
        match fs::read_to_string(manifest)
            .map_err(|error| error.to_string())
            .and_then(|source| {
                serde_json::from_str::<serde_json::Value>(&source)
                    .map_err(|error| error.to_string())
            }) {
            Ok(value) => {
                for key in [
                    "dependencies",
                    "devDependencies",
                    "optionalDependencies",
                    "peerDependencies",
                ] {
                    if value.get(key).is_some_and(|entry| {
                        entry.as_object().is_none_or(|entries| !entries.is_empty())
                    }) {
                        findings.push(format!("package.json: {key} must be absent or empty; repository tooling belongs in crates/xtask"));
                    }
                }
            }
            Err(error) => findings.push(format!("package.json: {error}")),
        }
    }
    for file in files {
        let extension = Path::new(file)
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(
            extension.as_deref(),
            Some("js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx")
        ) {
            continue;
        }
        let site = file.starts_with("scripts/docs-site/") || file.starts_with("scripts/home-site/");
        let browser_payload = matches!(
            file.as_str(),
            "crates/xtask/src/design_render_check.js" | "crates/xtask/src/design_render_harness.js"
        );
        if !site && !browser_payload {
            findings.push(format!("{file}: JavaScript/TypeScript tooling belongs in crates/xtask; only static sites and the embedded design browser payloads use JavaScript"));
        }
    }
    RuleReport::applied("repository-toolchain", files.len(), findings)
}

fn test_only(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute
            .path()
            .segments
            .last()
            .is_some_and(|part| part.ident == "test")
            || (attribute.path().is_ident("cfg")
                && attribute
                    .parse_args::<syn::Meta>()
                    .is_ok_and(|meta| cfg_without_tests(&meta) == Some(false)))
    })
}

fn cfg_without_tests(meta: &syn::Meta) -> Option<bool> {
    match meta {
        syn::Meta::Path(path) if path.is_ident("test") => Some(false),
        syn::Meta::List(list) => {
            let parts = list
                .parse_args_with(Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
                .ok()?;
            if list.path.is_ident("not") && parts.len() == 1 {
                return cfg_without_tests(parts.first()?).map(|value| !value);
            }
            let values = parts.iter().map(cfg_without_tests).collect::<Vec<_>>();
            if list.path.is_ident("all") {
                if values.contains(&Some(false)) {
                    Some(false)
                } else if values.iter().all(|value| *value == Some(true)) {
                    Some(true)
                } else {
                    None
                }
            } else if list.path.is_ident("any") {
                if values.contains(&Some(true)) {
                    Some(true)
                } else if values.iter().all(|value| *value == Some(false)) {
                    Some(false)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn item_attributes(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::ExternCrate(item) => &item.attrs,
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::ForeignMod(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Macro(item) => &item.attrs,
        syn::Item::Mod(item) => &item.attrs,
        syn::Item::Static(item) => &item.attrs,
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Trait(item) => &item.attrs,
        syn::Item::TraitAlias(item) => &item.attrs,
        syn::Item::Type(item) => &item.attrs,
        syn::Item::Union(item) => &item.attrs,
        syn::Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        if component == std::path::Component::ParentDir {
            normalized.pop();
        } else if component != std::path::Component::CurDir {
            normalized.push(component);
        }
    }
    normalized
}

struct RustPolicy<'a> {
    root: &'a Path,
    files: &'a BTreeSet<String>,
    file: PathBuf,
    module_dir: PathBuf,
    visited: BTreeSet<PathBuf>,
    findings: Vec<String>,
    allow_unsafe: bool,
}

impl RustPolicy<'_> {
    fn finding(&mut self, span: Span, message: &str) {
        let file = self.file.strip_prefix(self.root).unwrap_or(&self.file);
        self.findings.push(format!(
            "{}:{}: {message}",
            file.display(),
            span.start().line
        ));
    }

    fn scan(&mut self, file: PathBuf, module_dir: PathBuf) {
        let file = normalize(&file);
        let module_dir = normalize(&module_dir);
        if !self.visited.insert(file.clone()) {
            return;
        }
        let parent_file = std::mem::replace(&mut self.file, file.clone());
        let parent_dir = std::mem::replace(&mut self.module_dir, module_dir);
        match fs::read_to_string(&file)
            .map_err(|error| error.to_string())
            .and_then(|source| syn::parse_file(&source).map_err(|error| error.to_string()))
        {
            Ok(parsed) => {
                if !test_only(&parsed.attrs) {
                    self.visit_file(&parsed);
                }
            }
            Err(error) => self.finding(
                Span::call_site(),
                &format!("cannot parse Rust source: {error}"),
            ),
        }
        self.file = parent_file;
        self.module_dir = parent_dir;
    }

    fn tokens(&mut self, tokens: proc_macro2::TokenStream) {
        let tokens = tokens.into_iter().collect::<Vec<_>>();
        for part in &tokens {
            if !self.allow_unsafe && matches!(part, TokenTree::Ident(ident) if ident == "unsafe") {
                self.finding(
                    part.span(),
                    "unsafe Rust is confined to core-ffi and assist-llama",
                );
            }
            if let TokenTree::Group(group) = part {
                self.tokens(group.stream());
            }
        }
        for parts in tokens.windows(4) {
            if matches!(&parts[0], TokenTree::Punct(punct) if punct.as_char() == ':')
                && matches!(&parts[1], TokenTree::Punct(punct) if punct.as_char() == ':')
                && matches!(&parts[2], TokenTree::Ident(ident) if ident == "unwrap")
                && matches!(&parts[3], TokenTree::Group(group) if group.delimiter() == proc_macro2::Delimiter::Parenthesis)
            {
                self.finding(
                    parts[2].span(),
                    "product Rust must handle errors instead of .unwrap()",
                );
            }
        }
        for parts in tokens.windows(3) {
            if matches!(&parts[0], TokenTree::Punct(punct) if punct.as_char() == '.')
                && matches!(&parts[1], TokenTree::Ident(ident) if ident == "unwrap")
                && matches!(&parts[2], TokenTree::Group(group) if group.delimiter() == proc_macro2::Delimiter::Parenthesis)
            {
                self.finding(
                    parts[1].span(),
                    "product Rust must handle errors instead of .unwrap()",
                );
            }
        }
    }
}

impl<'ast> Visit<'ast> for RustPolicy<'_> {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !test_only(item_attributes(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if test_only(&module.attrs) {
            return;
        }
        if let Some((_, items)) = &module.content {
            let parent = self.module_dir.clone();
            self.module_dir.push(module.ident.to_string());
            for item in items {
                self.visit_item(item);
            }
            self.module_dir = parent;
            return;
        }
        let explicit = module.attrs.iter().find_map(|attribute| {
            if !attribute.path().is_ident("path") {
                return None;
            }
            match &attribute.meta {
                syn::Meta::NameValue(value) => match &value.value {
                    syn::Expr::Lit(value) => match &value.lit {
                        syn::Lit::Str(path) => {
                            self.file.parent().map(|parent| parent.join(path.value()))
                        }
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            }
        });
        let name = module.ident.to_string();
        let file = explicit.unwrap_or_else(|| {
            let flat = self.module_dir.join(format!("{name}.rs"));
            if flat.is_file() {
                flat
            } else {
                self.module_dir.join(&name).join("mod.rs")
            }
        });
        let file = normalize(&file);
        let relative = file
            .strip_prefix(self.root)
            .unwrap_or(&file)
            .to_string_lossy();
        if !self.files.contains(relative.as_ref()) {
            self.finding(
                module.span(),
                &format!("Rust module source is missing from the repository: {relative}"),
            );
            return;
        }
        let directory = if file.file_name().is_some_and(|name| name == "mod.rs") {
            file.parent().expect("module file has a parent").to_owned()
        } else {
            file.with_extension("")
        };
        self.scan(file, directory);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if test_only(&call.attrs) {
            return;
        }
        if call.method == "unwrap" {
            self.finding(
                call.method.span(),
                "product Rust must handle errors instead of .unwrap()",
            );
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if test_only(&call.attrs) {
            return;
        }
        if let syn::Expr::Path(path) = call.func.as_ref()
            && path.path.segments.len() > 1
            && path
                .path
                .segments
                .last()
                .is_some_and(|part| part.ident == "unwrap")
        {
            self.finding(
                path.span(),
                "product Rust must handle errors instead of .unwrap()",
            );
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        self.tokens(node.tokens.clone());
    }

    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        if !self.allow_unsafe && attribute.path().is_ident("unsafe") {
            self.finding(
                attribute.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_attribute(self, attribute);
    }

    fn visit_signature(&mut self, signature: &'ast syn::Signature) {
        if let Some(token) = signature.unsafety.filter(|_| !self.allow_unsafe) {
            self.finding(
                token.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_signature(self, signature);
    }

    fn visit_expr_unsafe(&mut self, expression: &'ast syn::ExprUnsafe) {
        if !self.allow_unsafe && !test_only(&expression.attrs) {
            self.finding(
                expression.unsafe_token.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_expr_unsafe(self, expression);
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if let Some(token) = item.unsafety.filter(|_| !self.allow_unsafe) {
            self.finding(
                token.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_item_impl(self, item);
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if let Some(token) = item.unsafety.filter(|_| !self.allow_unsafe) {
            self.finding(
                token.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_item_trait(self, item);
    }

    fn visit_item_foreign_mod(&mut self, item: &'ast syn::ItemForeignMod) {
        if let Some(token) = item.unsafety.filter(|_| !self.allow_unsafe) {
            self.finding(
                token.span(),
                "unsafe Rust is confined to core-ffi and assist-llama",
            );
        }
        visit::visit_item_foreign_mod(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if !test_only(&item.attrs) {
            visit::visit_impl_item_fn(self, item);
        }
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if !test_only(&item.attrs) {
            visit::visit_trait_item_fn(self, item);
        }
    }
}

fn rust_source_policy(root: &Path, files: &[String]) -> RuleReport {
    let files = files.iter().cloned().collect::<BTreeSet<_>>();
    let mut scanner = RustPolicy {
        root,
        files: &files,
        file: PathBuf::new(),
        module_dir: PathBuf::new(),
        visited: BTreeSet::new(),
        findings: Vec::new(),
        allow_unsafe: false,
    };
    let mut entries = BTreeSet::new();
    for file in &files {
        let parts = file.split('/').collect::<Vec<_>>();
        if parts.len() < 3 || parts[0] != "crates" {
            continue;
        }
        let allow_unsafe = matches!(parts[1], "core-ffi" | "assist-llama");
        if parts.len() == 3 && parts[2] == "Cargo.toml" {
            let manifest = fs::read_to_string(root.join(file))
                .map_err(|error| error.to_string())
                .and_then(|source| {
                    toml::from_str::<toml::Value>(&source).map_err(|error| error.to_string())
                });
            match manifest {
                Ok(manifest) => {
                    let targets = manifest.get("lib").into_iter().chain(
                        manifest
                            .get("bin")
                            .and_then(toml::Value::as_array)
                            .into_iter()
                            .flatten(),
                    );
                    for target in targets {
                        if let Some(path) = target.get("path").and_then(toml::Value::as_str) {
                            let path = normalize(&root.join("crates").join(parts[1]).join(path));
                            let relative = path
                                .strip_prefix(root)
                                .unwrap_or(&path)
                                .to_string_lossy()
                                .into_owned();
                            if files.contains(&relative) {
                                entries.insert((path, allow_unsafe));
                            } else {
                                scanner.findings.push(format!("{file}: target source is missing from the repository: {relative}"));
                            }
                        }
                    }
                }
                Err(error) => scanner
                    .findings
                    .push(format!("{file}: cannot read Rust targets: {error}")),
            }
        }
        if parts.len() < 4 || parts[2] != "src" {
            continue;
        }
        let entry = parts.len() == 4 && matches!(parts[3], "lib.rs" | "main.rs");
        let binary = parts.get(3) == Some(&"bin")
            && ((parts.len() == 5 && file.ends_with(".rs"))
                || (parts.len() == 6 && parts[5] == "main.rs"));
        if entry || binary {
            entries.insert((root.join(file), allow_unsafe));
        }
    }
    for (path, allow_unsafe) in entries {
        scanner.allow_unsafe = allow_unsafe;
        scanner.scan(
            path.clone(),
            path.parent().expect("entry file has a parent").to_owned(),
        );
    }
    RuleReport::applied(
        "rust-source-policy",
        scanner.visited.len(),
        scanner.findings,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write(root: &Path, path: &str, source: &str) {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }

    #[test]
    fn plan_archives_are_path_components_not_product_names() {
        let files = strings(&[
            "plans/next.md",
            ".claude/plans/ship.md",
            ".cursor/ARCHIVES/old.mdc",
            "docs/archive/nested/old.md",
            "crates/domain/src/read/plan.rs",
            "contracts/query-plan-allowlist.json",
            "mobile/iosApp/Sources/NotificationPlan.swift",
            "docs/architecture/why.md",
        ]);
        let report = no_plan_archives(&files);
        assert_eq!(report.findings.len(), 4, "{:?}", report.findings);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| !finding.contains("crates/domain"))
        );
    }

    #[test]
    fn inventory_sees_new_files_ignores_build_output_and_allows_deletions() {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "--quiet"]);
        write(root.path(), ".gitignore", "target/\n");
        write(root.path(), "archives/deleted.md", "old");
        git(root.path(), &["add", "."]);
        fs::remove_file(root.path().join("archives/deleted.md")).unwrap();
        write(root.path(), "target/plans/generated.md", "ignored");
        write(root.path(), "new folder/Plans/a file.md", "new");
        let files = repository_files(root.path()).unwrap();
        assert_eq!(
            files,
            strings(&[".gitignore", "new folder/Plans/a file.md"])
        );
        assert_eq!(no_plan_archives(&files).findings.len(), 1);
        std::os::unix::fs::symlink("missing-target", root.path().join("archives/dangling.md"))
            .unwrap();
        git(root.path(), &["add", "archives/dangling.md"]);
        let files = repository_files(root.path()).unwrap();
        assert!(files.contains(&"archives/dangling.md".to_owned()));
        assert_eq!(no_plan_archives(&files).findings.len(), 2);
    }

    #[test]
    fn repository_inventory_errors_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let reports = all(root.path());
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].name, "repository-policy");
        assert!(!reports[0].findings.is_empty());
    }

    #[test]
    fn static_sites_and_browser_payloads_do_not_open_a_tooling_escape_hatch() {
        let root = tempfile::tempdir().unwrap();
        let allowed = strings(&[
            "scripts/docs-site/build.mjs",
            "scripts/home-site/public/assets/home.js",
            "crates/xtask/src/design_render_check.js",
            "crates/xtask/src/design_render_harness.js",
        ]);
        assert!(
            repository_toolchain(root.path(), &allowed)
                .findings
                .is_empty()
        );
        for file in [
            "scripts/check.mjs",
            "scripts/docs-site-impostor/check.mjs",
            "crates/xtask/src/check.js",
            "mobile/tooling.ts",
        ] {
            assert_eq!(
                repository_toolchain(root.path(), &strings(&[file]))
                    .findings
                    .len(),
                1,
                "{file}"
            );
        }
        let manifest = strings(&["package.json"]);
        for source in [
            r#"{"dependencies":{"typescript":"*"}}"#,
            r#"{"devDependencies":{"lint":"1"}}"#,
            r#"{"optionalDependencies":{"runner":"1"}}"#,
            r#"{"peerDependencies":false}"#,
            "{",
        ] {
            write(root.path(), "package.json", source);
            assert!(
                !repository_toolchain(root.path(), &manifest)
                    .findings
                    .is_empty(),
                "{source}"
            );
        }
        write(
            root.path(),
            "package.json",
            r#"{"dependencies":{},"scripts":{"docs:build":"node scripts/docs-site/build.mjs"}}"#,
        );
        assert!(
            repository_toolchain(root.path(), &manifest)
                .findings
                .is_empty()
        );
    }

    #[test]
    fn test_configuration_requires_test_to_be_necessary() {
        for condition in [
            "test",
            "all(test, feature = \"x\")",
            "not(not(test))",
            "any(test)",
        ] {
            let meta = syn::parse_str(condition).unwrap();
            assert_eq!(cfg_without_tests(&meta), Some(false), "{condition}");
        }
        for condition in [
            "any(test, feature = \"x\")",
            "feature = \"x\"",
            "not(test)",
            "all()",
        ] {
            let meta = syn::parse_str(condition).unwrap();
            assert_ne!(cfg_without_tests(&meta), Some(false), "{condition}");
        }
    }

    #[test]
    fn ast_finds_split_calls_and_macro_arguments_without_matching_text_or_tests() {
        let root = tempfile::tempdir().unwrap();
        let file = "crates/sample/src/lib.rs";
        write(
            root.path(),
            file,
            r#"
fn product(value: Option<u8>) {
    let _ = ".unwrap()";
    // value.unwrap();
    let _ = value
        . /* call */ unwrap ();
    assert_eq!(value.unwrap(), 1);
}
#[cfg(test)]
mod tests { fn helper() { None::<u8>.unwrap(); } }
#[test]
fn unit() { None::<u8>.unwrap(); }
#[cfg(any(test, feature = "x"))]
fn optional_product() { None::<u8>.unwrap(); }
"#,
        );
        let report = rust_source_policy(root.path(), &strings(&[file]));
        assert_eq!(report.findings.len(), 3, "{:?}", report.findings);
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.contains("product Rust"))
        );
    }

    #[test]
    fn production_modules_are_scanned_but_external_test_trees_are_not() {
        let root = tempfile::tempdir().unwrap();
        let files = strings(&[
            "crates/sample/src/lib.rs",
            "crates/sample/src/real.rs",
            "crates/sample/src/real/child.rs",
            "crates/sample/src/tests.rs",
        ]);
        write(root.path(), &files[0], "mod real; #[cfg(test)] mod tests;");
        write(root.path(), &files[1], "mod child;");
        write(
            root.path(),
            &files[2],
            "pub fn f() { None::<u8>.unwrap(); }",
        );
        write(
            root.path(),
            &files[3],
            "this file need not parse because tests are not product",
        );
        let report = rust_source_policy(root.path(), &files);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert!(report.findings[0].starts_with("crates/sample/src/real/child.rs:"));
        assert!(matches!(report.state, crate::rules::RuleState::Applied(3)));
    }

    #[test]
    fn custom_manifest_targets_cannot_bypass_source_policy() {
        let root = tempfile::tempdir().unwrap();
        let files = strings(&[
            "crates/sample/Cargo.toml",
            "crates/sample/application/entry.rs",
        ]);
        write(
            root.path(),
            &files[0],
            r#"[lib]
path = "application/entry.rs"
"#,
        );
        write(
            root.path(),
            &files[1],
            "pub fn f() { let _ = Option::unwrap(Some(1)); }",
        );
        let report = rust_source_policy(root.path(), &files);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert!(report.findings[0].contains("product Rust"));
    }

    #[test]
    fn unsafe_is_confined_to_the_two_ffi_crates() {
        let root = tempfile::tempdir().unwrap();
        for name in ["sample", "core-ffi", "assist-llama"] {
            let file = format!("crates/{name}/src/lib.rs");
            write(
                root.path(),
                &file,
                r#"
unsafe trait Marker {}
unsafe impl Marker for u8 {}
unsafe extern "C" { fn foreign(); }
pub unsafe fn call() { unsafe { foreign(); } }
"#,
            );
            let report = rust_source_policy(root.path(), &[file]);
            assert_eq!(
                report.findings.len(),
                if name == "sample" { 5 } else { 0 },
                "{:?}",
                report.findings
            );
        }
    }

    #[test]
    fn source_parse_and_module_inventory_failures_cannot_look_clean() {
        let root = tempfile::tempdir().unwrap();
        let file = "crates/sample/src/lib.rs";
        for source in ["fn broken(", "mod missing;"] {
            write(root.path(), file, source);
            assert!(
                !rust_source_policy(root.path(), &strings(&[file]))
                    .findings
                    .is_empty()
            );
        }
    }
}
