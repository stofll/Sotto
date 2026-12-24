use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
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
        "docs" => run_bun_inherit(&root, &["scripts/check-docs.mjs"]),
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
         \x20 dev [tauri args]         Prepare Sherpa runtime and run `bun run tauri dev`\n\
         \x20 build [--frontend-only]  Build frontend or prepare Sherpa + `bun run tauri build`\n\
         \x20 bundle [--setup]         Check startup JS bundle budgets in desktop/dist\n\
         \x20 i18n [--keys]            Check i18n keys and eager t() calls via Bun\n\
         \x20 check [--all]            Run desktop checks in parallel (--all adds setup, site, scripts)\n\
         \x20 scripts-test             Run scripts/*.test.mjs in parallel via Bun\n\
         \x20 site-check               Run site typecheck, tests, and Astro build via Bun\n\
         \x20 docs                     Check documentation size budgets, index, and local links"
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
                let res = run_bun_captured(&desktop, &["x", "--bun", "tsgo", "--noEmit"])
                    .and_then(|_| {
                        run_bun_captured(
                            &desktop,
                            &[
                                "x",
                                "--bun",
                                "tsgo",
                                "--noEmit",
                                "-p",
                                "../tests/ui/tsconfig.json",
                            ],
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
                let res = run_bun_captured(&desktop, &["x", "--bun", "vite", "build"])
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
                let res = run_bun_captured(&desktop, &["x", "--bun", "tsgo", "--noEmit"])
                    .and_then(|_| {
                        run_bun_captured(
                            &desktop,
                            &[
                                "x",
                                "--bun",
                                "tsgo",
                                "--noEmit",
                                "-p",
                                "../tests/ui/tsconfig.json",
                            ],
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
                let res = run_bun_captured(&desktop, &["x", "--bun", "vite", "build"])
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
                    &[
                        "x",
                        "--bun",
                        "vite",
                        "build",
                        "--config",
                        "vite.setup.config.ts",
                    ],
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
            scope.spawn(|| {
                let t0 = Instant::now();
                let res = run_bun_captured(root, &["scripts/check-docs.mjs"]).map(|_| ());
                TaskResult {
                    name: "docs gate",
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
                    run_bun_captured(root, &["test", "--timeout", "30000", &path_str])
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
                    let res = run_bun_captured(root, &["test", "--timeout", "30000", &path_str])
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
    let script = if setup { "setup:check" } else { "bundle:check" };
    run_bun_captured(&root.join("desktop"), &["run", script])
}

fn run_tauri(root: &Path, subcommand: &str, args: &[String]) -> Result<(), String> {
    let mut command = vec!["run", "tauri", subcommand];
    command.extend(args.iter().map(String::as_str));
    run_bun_inherit(&root.join("desktop"), &command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_check_reports_oversized_setup_assets() {
        let root = env::temp_dir().join(format!("sotto-bundle-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let desktop = root.join("desktop");
        let dist = desktop.join("setup/dist");
        fs::create_dir_all(&dist).unwrap();
        for file in ["package.json", "check-bundle-size.mjs"] {
            fs::copy(
                repo_root().unwrap().join("desktop").join(file),
                desktop.join(file),
            )
            .unwrap();
        }
        fs::write(
            dist.join("index.html"),
            r#"<script src="/main.js"></script><link rel="modulepreload" href="/shared.js">"#,
        )
        .unwrap();
        fs::write(dist.join("main.js"), vec![0; 200_000]).unwrap();
        fs::write(dist.join("shared.js"), vec![0; 200_000]).unwrap();
        let result = check_bundle_size_captured(&root, true);
        fs::remove_dir_all(&root).unwrap();
        let error = result.unwrap_err();
        assert!(
            error.contains("400.0 kB") && error.contains("shared.js"),
            "{error}"
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn tauri_preserves_windows_runtime_paths_and_build_arguments() {
        let root = env::temp_dir().join(format!("sotto O'Brien Тест-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let scripts = root.join("scripts");
        let desktop = root.join("desktop");
        let cli = desktop.join("node_modules/@tauri-apps/cli");
        fs::create_dir_all(&cli).unwrap();
        fs::create_dir(desktop.join("src-tauri")).unwrap();
        fs::create_dir_all(scripts.join("runtime")).unwrap();
        fs::write(scripts.join("runtime/test.dll"), "fixture").unwrap();
        fs::copy(
            repo_root().unwrap().join("desktop/package.json"),
            desktop.join("package.json"),
        )
        .unwrap();
        fs::copy(
            repo_root().unwrap().join("scripts/verified-tauri.mjs"),
            scripts.join("verified-tauri.mjs"),
        )
        .unwrap();
        fs::write(
            scripts.join("fetch-sherpa-runtime.ps1"),
            "param($Target)\nJoin-Path $PSScriptRoot 'runtime'",
        )
        .unwrap();
        fs::write(
            desktop.join("src-tauri/prepare-native-libs.ps1"),
            "param($LibraryDirectory)\nif (!$LibraryDirectory) { throw 'Missing runtime' }",
        )
        .unwrap();
        fs::write(
            cli.join("tauri.js"),
            r#"const assert = require("node:assert/strict");
            const fs = require("node:fs");
            // Windows may expose the same directory through its long name or 8.3 alias.
            const dll = require("node:path").join(process.env.SHERPA_ONNX_LIB_DIR, "test.dll");
            assert.equal(fs.readFileSync(dll, "utf8"), "fixture");
            const target = "x86_64-pc-windows-msvc";
            assert.equal(process.env.CARGO_BUILD_TARGET, target);
            assert.deepEqual(process.argv.slice(2), ["build", "--target", target, "--", "--locked"]);
            fs.writeFileSync("cli-ran", "ok");"#,
        )
        .unwrap();
        let result = run_tauri(
            &root,
            "build",
            &[
                "--target".into(),
                "x86_64-pc-windows-msvc".into(),
                "--".into(),
                "--locked".into(),
            ],
        );
        let ran = desktop.join("cli-ran").is_file();
        fs::remove_dir_all(&root).unwrap();
        result.unwrap();
        assert!(ran, "Bun exited successfully without running Tauri");
    }
}
