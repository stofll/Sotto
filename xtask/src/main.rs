use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xtask error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        print_usage();
        return Err("missing subcommand".into());
    };
    let rest: Vec<String> = args.collect();
    let root = repo_root()?;

    match cmd.as_str() {
        "dev" => run_tauri(&root, "dev", &rest),
        "build" => {
            if rest.iter().any(|arg| arg == "--frontend-only") {
                run_bun_inherit(&root.join("desktop"), &["run", "build"])?;
                check_bundle_size(&root, false)
            } else {
                run_tauri(&root, "build", &rest)
            }
        }
        "bundle" => {
            let setup = rest.iter().any(|arg| arg == "--setup");
            check_bundle_size(&root, setup)
        }
        "i18n" => run_i18n(&root, rest.iter().any(|arg| arg == "--keys")),
        "check" => {
            if rest.iter().any(|arg| arg == "--all") {
                run_all_checks(&root)
            } else {
                run_parallel_check(&root)
            }
        }
        "scripts-test" => run_scripts_tests(&root),
        "site-check" => run_site_check(&root),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => {
            print_usage();
            Err(format!("unknown subcommand: {other}"))
        }
    }
}

fn print_usage() {
    eprintln!(
        "Usage: cargo xtask <command> [args]\n\
         \n\
         Commands:\n\
         \x20 dev [tauri args]         Prepare Sherpa runtime and run `cargo tauri dev`\n\
         \x20 build [--frontend-only]  Build frontend or prepare Sherpa + `cargo tauri build`\n\
         \x20 bundle [--setup]         Check startup JS bundle budgets in desktop/dist\n\
         \x20 i18n [--keys]            Check i18n keys and eager t() calls via Bun\n\
         \x20 check [--all]            Run desktop checks in parallel (--all adds setup, site, scripts)\n\
         \x20 scripts-test             Run scripts/*.test.mjs in parallel via Bun\n\
         \x20 site-check               Run site typecheck, tests, and Astro build via Bun"
    );
}

fn repo_root() -> Result<PathBuf, String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "could not resolve repository root".into())
}

fn run_bun_inherit(dir: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("bun")
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|e| format!("failed to run `bun {}`: {e}", args.join(" ")))?;
    if !status.success() {
        return Err(format!("`bun {}` exited with {status}", args.join(" ")));
    }
    Ok(())
}

fn run_bun_captured(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("bun")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("failed to run `bun {}`: {e}", args.join(" ")))?;
    let mut combined = String::new();
    combined.push_str(&String::from_utf8_lossy(&output.stdout));
    if !output.stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    if !output.status.success() {
        return Err(format!(
            "`bun {}` exited with {}\n{}",
            args.join(" "),
            output.status,
            combined.trim()
        ));
    }
    Ok(combined)
}

fn run_i18n(root: &Path, rewrite_keys: bool) -> Result<(), String> {
    let desktop = root.join("desktop");
    if rewrite_keys {
        run_bun_inherit(&desktop, &["check-i18n.mjs", "--keys"])?;
        run_bun_inherit(&desktop, &["find-eager-t.mjs"])
    } else {
        thread::scope(|scope| {
            let h1 = scope.spawn(|| run_bun_captured(&desktop, &["check-i18n.mjs"]));
            let h2 = scope.spawn(|| run_bun_captured(&desktop, &["find-eager-t.mjs"]));
            let r1 = h1
                .join()
                .map_err(|_| "check-i18n thread panicked".to_string())?;
            let r2 = h2
                .join()
                .map_err(|_| "find-eager-t thread panicked".to_string())?;
            match (r1, r2) {
                (Ok(out1), Ok(out2)) => {
                    print!("{out1}{out2}");
                    Ok(())
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            }
        })
    }
}

struct TaskResult {
    name: &'static str,
    elapsed: Duration,
    result: Result<(), String>,
}

fn run_parallel_check(root: &Path) -> Result<(), String> {
    let total_start = Instant::now();
    let desktop = root.join("desktop");

    let results: Vec<TaskResult> = thread::scope(|scope| {
        let handles = vec![
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["x", "tsgo", "--noEmit"])
                    .and_then(|_| {
                        run_bun_captured(
                            &desktop,
                            &["x", "tsgo", "--noEmit", "-p", "../tests/ui/tsconfig.json"],
                        )
                    })
                    .map(|_| ());
                TaskResult {
                    name: "tsgo (+ui)",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["x", "vite", "build"])
                    .and_then(|_| check_bundle_size_captured(root, false).map(|_| ()));
                TaskResult {
                    name: "vite + bundle",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["check-i18n.mjs"]).map(|_| ());
                TaskResult {
                    name: "i18n keys",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["find-eager-t.mjs"]).map(|_| ());
                TaskResult {
                    name: "i18n eager-t",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["run", "lint"]).map(|_| ());
                TaskResult {
                    name: "oxlint",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["run", "test"]).map(|_| ());
                TaskResult {
                    name: "vitest",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
        ];

        handles
            .into_iter()
            .map(|h| h.join().expect("check worker thread panicked"))
            .collect()
    });

    let mut failed = false;
    for item in &results {
        match &item.result {
            Ok(()) => println!("✓ {:14} ({:.2}s)", item.name, item.elapsed.as_secs_f64()),
            Err(err) => {
                failed = true;
                eprintln!(
                    "✗ {:14} ({:.2}s)\n{err}\n",
                    item.name,
                    item.elapsed.as_secs_f64()
                );
            }
        }
    }
    println!(
        "Total wall time: {:.2}s",
        total_start.elapsed().as_secs_f64()
    );

    if failed {
        return Err("one or more checks failed".into());
    }
    Ok(())
}

fn run_all_checks(root: &Path) -> Result<(), String> {
    let total_start = Instant::now();
    let desktop = root.join("desktop");
    let site = root.join("site");

    let results: Vec<TaskResult> = thread::scope(|scope| {
        let handles = vec![
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["x", "tsgo", "--noEmit"])
                    .and_then(|_| {
                        run_bun_captured(
                            &desktop,
                            &["x", "tsgo", "--noEmit", "-p", "../tests/ui/tsconfig.json"],
                        )
                    })
                    .map(|_| ());
                TaskResult {
                    name: "tsgo (+ui)",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["x", "vite", "build"])
                    .and_then(|_| check_bundle_size_captured(root, false).map(|_| ()));
                TaskResult {
                    name: "vite + bundle",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(
                    &desktop,
                    &["x", "vite", "build", "--config", "vite.setup.config.ts"],
                )
                .and_then(|_| check_bundle_size_captured(root, true).map(|_| ()));
                TaskResult {
                    name: "setup + bundle",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["check-i18n.mjs"]).map(|_| ());
                TaskResult {
                    name: "i18n keys",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["find-eager-t.mjs"]).map(|_| ());
                TaskResult {
                    name: "i18n eager-t",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["run", "lint"]).map(|_| ());
                TaskResult {
                    name: "oxlint",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&desktop, &["run", "test"]).map(|_| ());
                TaskResult {
                    name: "vitest",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&site, &["run", "typecheck"]).map(|_| ());
                TaskResult {
                    name: "site typecheck",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&site, &["run", "build"])
                    .and_then(|_| run_bun_captured(&site, &["run", "test"]))
                    .map(|_| ());
                TaskResult {
                    name: "site build+test",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_scripts_tests_quiet(root);
                TaskResult {
                    name: "scripts tests",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
        ];

        handles
            .into_iter()
            .map(|h| h.join().expect("check --all worker thread panicked"))
            .collect()
    });

    let mut failed = false;
    for item in &results {
        match &item.result {
            Ok(()) => println!("✓ {:15} ({:.2}s)", item.name, item.elapsed.as_secs_f64()),
            Err(err) => {
                failed = true;
                eprintln!(
                    "✗ {:15} ({:.2}s)\n{err}\n",
                    item.name,
                    item.elapsed.as_secs_f64()
                );
            }
        }
    }
    println!(
        "All checks wall time: {:.2}s",
        total_start.elapsed().as_secs_f64()
    );

    if failed {
        return Err("one or more checks failed".into());
    }
    Ok(())
}

fn run_scripts_tests_quiet(root: &Path) -> Result<(), String> {
    let scripts_dir = root.join("scripts");
    let mut test_files: Vec<PathBuf> = fs::read_dir(&scripts_dir)
        .map_err(|e| format!("failed to read {}: {e}", scripts_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".test.mjs"))
        })
        .collect();
    test_files.sort();
    if test_files.is_empty() {
        return Err("no scripts/*.test.mjs files found".into());
    }
    let errors: Vec<String> = thread::scope(|scope| {
        let handles: Vec<_> = test_files
            .iter()
            .map(|file| {
                scope.spawn(move || {
                    let path_str = file.to_string_lossy().to_string();
                    run_bun_captured(
                        root,
                        &["test", "--concurrent", "--timeout", "30000", &path_str],
                    )
                    .err()
                    .map(|e| format!("{}: {e}", file.display()))
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().expect("script test thread panicked"))
            .collect()
    });
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn run_scripts_tests(root: &Path) -> Result<(), String> {
    let total_start = Instant::now();
    let scripts_dir = root.join("scripts");
    let mut test_files: Vec<PathBuf> = fs::read_dir(&scripts_dir)
        .map_err(|e| format!("failed to read {}: {e}", scripts_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".test.mjs"))
        })
        .collect();
    test_files.sort();

    if test_files.is_empty() {
        return Err("no scripts/*.test.mjs files found".into());
    }

    let results: Vec<(String, Duration, Result<(), String>)> = thread::scope(|scope| {
        let handles: Vec<_> = test_files
            .iter()
            .map(|file| {
                scope.spawn(move || {
                    let t0 = Instant::now();
                    let label = file
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    let path_str = file.to_string_lossy().to_string();
                    let res = run_bun_captured(
                        root,
                        &["test", "--concurrent", "--timeout", "30000", &path_str],
                    )
                    .map(|_| ());
                    (label, t0.elapsed(), res)
                })
            })
            .collect();

        handles
            .into_iter()
            .map(|h| h.join().expect("script test thread panicked"))
            .collect()
    });

    let mut failed = false;
    for (name, elapsed, res) in results {
        match res {
            Ok(()) => println!("✓ {:40} ({:.2}s)", name, elapsed.as_secs_f64()),
            Err(err) => {
                failed = true;
                eprintln!("✗ {:40} ({:.2}s)\n{err}\n", name, elapsed.as_secs_f64());
            }
        }
    }
    println!(
        "Scripts tests wall time: {:.2}s",
        total_start.elapsed().as_secs_f64()
    );

    if failed {
        return Err("one or more script tests failed".into());
    }
    Ok(())
}

fn run_site_check(root: &Path) -> Result<(), String> {
    let total_start = Instant::now();
    let site = root.join("site");

    let results: Vec<TaskResult> = thread::scope(|scope| {
        let handles = vec![
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&site, &["run", "typecheck"]).map(|_| ());
                TaskResult {
                    name: "site typecheck",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(&site, &["run", "build"])
                    .and_then(|_| run_bun_captured(&site, &["run", "test"]))
                    .map(|_| ());
                TaskResult {
                    name: "site build+test",
                    elapsed: t0.elapsed(),
                    result: res,
                }
            }),
        ];

        handles
            .into_iter()
            .map(|h| h.join().expect("site check thread panicked"))
            .collect()
    });

    let mut failed = false;
    for item in &results {
        match &item.result {
            Ok(()) => println!("✓ {:14} ({:.2}s)", item.name, item.elapsed.as_secs_f64()),
            Err(err) => {
                failed = true;
                eprintln!(
                    "✗ {:14} ({:.2}s)\n{err}\n",
                    item.name,
                    item.elapsed.as_secs_f64()
                );
            }
        }
    }
    println!(
        "Site check wall time: {:.2}s",
        total_start.elapsed().as_secs_f64()
    );

    if failed {
        return Err("one or more site checks failed".into());
    }
    Ok(())
}

fn check_bundle_size(root: &Path, setup: bool) -> Result<(), String> {
    let summary = check_bundle_size_captured(root, setup)?;
    print!("{summary}");
    Ok(())
}

fn check_bundle_size_captured(root: &Path, setup: bool) -> Result<String, String> {
    let budgets: &[(&str, f64)] = if setup {
        &[("index.html", 330.0)]
    } else {
        &[("index.html", 570.0), ("overlay.html", 330.0)]
    };

    let dist_dir = if setup {
        root.join("desktop").join("setup").join("dist")
    } else {
        root.join("desktop").join("dist")
    };

    let mut out = String::new();
    let mut failed = false;
    for (page, budget_kb) in budgets {
        let page_path = dist_dir.join(page);
        let html = match fs::read_to_string(&page_path) {
            Ok(content) => content,
            Err(_) => {
                out.push_str(&format!(
                    "✗ {page}: missing in {} — run frontend build first\n",
                    dist_dir.display()
                ));
                failed = true;
                continue;
            }
        };

        let assets = extract_js_assets(&html);
        if assets.is_empty() {
            out.push_str(&format!("✗ {page}: no JS assets found in entry HTML\n"));
            failed = true;
            continue;
        }

        let mut total_bytes: u64 = 0;
        let mut sizes = Vec::with_capacity(assets.len());
        for asset in &assets {
            let asset_path = dist_dir.join(asset);
            let len = fs::metadata(&asset_path)
                .map_err(|e| format!("failed to stat {}: {e}", asset_path.display()))?
                .len();
            total_bytes += len;
            sizes.push((asset.as_str(), len as f64 / 1000.0));
        }

        let kb = total_bytes as f64 / 1000.0;
        let mark = if kb > *budget_kb { "✗" } else { "✓" };
        out.push_str(&format!(
            "{mark} {page}: {kb:.1} kB JS / budget {budget_kb:.0} kB ({} chunk(s))\n",
            assets.len()
        ));
        if kb > *budget_kb {
            for (asset, asset_kb) in sizes {
                out.push_str(&format!("    {asset_kb:.1} kB  {asset}\n"));
            }
            failed = true;
        }
    }

    if failed {
        return Err(format!("startup JS bundle exceeded budget\n{out}"));
    }
    Ok(out)
}

fn extract_js_assets(html: &str) -> Vec<String> {
    let mut refs = BTreeSet::new();
    for tag in html.split('<').skip(1) {
        let Some((head, _)) = tag.split_once('>') else {
            continue;
        };
        let lower = head.to_ascii_lowercase();
        if lower.starts_with("script") {
            if let Some(src) = extract_attr(head, "src") {
                if let Some(asset) = src.strip_prefix('/') {
                    if asset.ends_with(".js") {
                        refs.insert(asset.to_string());
                    }
                }
            }
        } else if lower.starts_with("link") && lower.contains("rel=\"modulepreload\"") {
            if let Some(href) = extract_attr(head, "href") {
                if let Some(asset) = href.strip_prefix('/') {
                    if asset.ends_with(".js") {
                        refs.insert(asset.to_string());
                    }
                }
            }
        }
    }
    refs.into_iter().collect()
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("{name}=\"");
    let start = tag.find(&pattern)? + pattern.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn run_tauri(root: &Path, subcommand: &str, args: &[String]) -> Result<(), String> {
    let desktop = root.join("desktop");
    let mut cmd = Command::new("bun");
    cmd.arg("x")
        .arg("tauri")
        .arg(subcommand)
        .args(args)
        .current_dir(&desktop);

    if subcommand == "build" || subcommand == "bundle" {
        if let Some(target) = parse_target_arg(args) {
            if target != "universal-apple-darwin" {
                cmd.env("CARGO_BUILD_TARGET", target);
            }
        }
    }

    if subcommand == "dev" || subcommand == "build" {
        if let Some(lib_dir) = prepare_sherpa_runtime(root)? {
            cmd.env("SHERPA_ONNX_LIB_DIR", lib_dir);
        }
    }

    let status = cmd
        .status()
        .map_err(|e| format!("failed to run `cargo tauri {subcommand}`: {e}"))?;
    if !status.success() {
        return Err(format!("`cargo tauri {subcommand}` exited with {status}"));
    }
    Ok(())
}

fn parse_target_arg(args: &[String]) -> Option<&str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--target" || arg == "-t" {
            return iter.next().map(String::as_str);
        }
        if let Some(val) = arg.strip_prefix("--target=") {
            return Some(val);
        }
    }
    None
}

fn prepare_sherpa_runtime(root: &Path) -> Result<Option<String>, String> {
    let scripts = root.join("scripts");
    let (program, args): (&str, Vec<String>) = match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => (
            "sh",
            vec![
                scripts
                    .join("fetch-sherpa-runtime.sh")
                    .display()
                    .to_string(),
                "osx-arm64-static".into(),
            ],
        ),
        ("linux", "x86_64") => (
            "sh",
            vec![
                scripts
                    .join("fetch-sherpa-runtime.sh")
                    .display()
                    .to_string(),
                "linux-x64-shared".into(),
            ],
        ),
        ("windows", "x86_64") => {
            let fetch = scripts.join("fetch-sherpa-runtime.ps1");
            let stage = root
                .join("desktop")
                .join("src-tauri")
                .join("prepare-native-libs.ps1");
            let script = format!(
                "$ErrorActionPreference = 'Stop'; \
                 $libDir = & '{}' -Target win-x64-shared; \
                 & '{}' -LibraryDirectory $libDir; $libDir",
                fetch.display(),
                stage.display()
            );
            (
                "powershell.exe",
                vec![
                    "-NoProfile".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-Command".into(),
                    script,
                ],
            )
        }
        ("linux", _) => return Ok(None),
        (os, arch) => {
            return Err(format!(
                "no verified Sherpa runtime is pinned for {os}/{arch}"
            ))
        }
    };

    let mut cmd = Command::new(program);
    cmd.args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    if cfg!(windows) {
        cmd.env_remove("PSModulePath");
    }

    let output = cmd
        .output()
        .map_err(|e| format!("failed to prepare Sherpa runtime via {program}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Sherpa runtime preparation failed ({})",
            output.status
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.trim().lines().collect();
    let Some(lib_dir) = lines.last() else {
        return Err("Sherpa runtime preparation returned no library directory".into());
    };
    for line in &lines[..lines.len().saturating_sub(1)] {
        println!("{line}");
    }
    Ok(Some((*lib_dir).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_script_and_modulepreload_assets() {
        let html = r#"
            <script type="module" crossorigin src="/assets/index-abc.js"></script>
            <link rel="modulepreload" crossorigin href="/assets/vendor-123.js">
            <link rel="stylesheet" href="/assets/index.css">
        "#;
        assert_eq!(
            extract_js_assets(html),
            vec!["assets/index-abc.js", "assets/vendor-123.js"]
        );
    }

    #[test]
    fn parses_target_flag_forms() {
        assert_eq!(
            parse_target_arg(&["--target".into(), "aarch64-apple-darwin".into()]),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(
            parse_target_arg(&["--target=x86_64-pc-windows-msvc".into()]),
            Some("x86_64-pc-windows-msvc")
        );
        assert_eq!(parse_target_arg(&["--debug".into()]), None);
    }
}
