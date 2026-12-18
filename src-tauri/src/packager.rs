use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::commands::{detect_package_manager, push_log, ProjectBinding};
use crate::error::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageMode {
    Static,
    Bundle,
}

impl PackageMode {
    pub fn parse(s: &str) -> Result<Self, AppError> {
        match s {
            "static" => Ok(Self::Static),
            "bundle" => Ok(Self::Bundle),
            other => Err(AppError::Config(format!("未知的打包模式: {other}"))),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Bundle => "bundle",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PackageResult {
    pub zip_path: String,
    pub native_modules: Vec<String>,
}

fn emit_progress(app: &AppHandle, path: &str, stage: &str, percent: u8) {
    let _ = app.emit(
        "package_progress",
        serde_json::json!({
            "path": path,
            "stage": stage,
            "percent": percent,
        }),
    );
}

pub async fn package_project(
    app: &AppHandle,
    binding: &ProjectBinding,
    nodepilot_dir: &Path,
    log_buffers: &Arc<Mutex<HashMap<String, Vec<String>>>>,
    node_bin_dir: &Path,
    process_path: &str,
    mode: PackageMode,
) -> Result<PackageResult, AppError> {
    let project_dir = PathBuf::from(&binding.path);
    let pkg_path = project_dir.join("package.json");
    if !pkg_path.exists() {
        return Err(AppError::NotFound(format!(
            "package.json not found in {}",
            project_dir.display()
        )));
    }

    let pkg_content = fs::read_to_string(&pkg_path).map_err(|e| AppError::Io(e.to_string()))?;
    let pkg_json: serde_json::Value =
        serde_json::from_str(&pkg_content).map_err(|e| AppError::Parse(e.to_string()))?;
    let package_manager = pkg_json
        .get("packageManager")
        .and_then(|v| v.as_str())
        .and_then(parse_package_manager);

    let detected_pm = detect_package_manager(&project_dir).to_string();
    // 只有当 package.json 声明的包管理器与锁文件对应的包管理器一致时才用 Corepack 固定版本
    let pinned = package_manager.filter(|(tool, _)| tool == &detected_pm);
    let pm = detected_pm.as_str();

    let lockfile = find_lockfile(&project_dir).ok_or_else(|| {
        AppError::Config(
            "未找到依赖锁文件（pnpm-lock.yaml / package-lock.json / yarn.lock），请先安装依赖"
                .to_string(),
        )
    })?;

    let use_corepack = pinned.is_some()
        && node_bin_dir
            .join(if cfg!(windows) { "corepack.cmd" } else { "corepack" })
            .exists();

    push_log(
        app,
        log_buffers,
        &binding.path,
        format!(
            "[nodepilot] 开始打包（模式: {}，包管理器: {}，锁文件: {}）",
            mode.label(),
            pm,
            lockfile
        ),
    );

    // 1. 按锁文件安装依赖
    emit_progress(app, &binding.path, "installing", 10);
    let install_args: Vec<&str> = match pm {
        "pnpm" => vec!["install", "--frozen-lockfile"],
        "yarn" => vec!["install", "--frozen-lockfile"],
        _ => vec!["ci"],
    };
    let (program, args) = pm_command(pm, &pinned, use_corepack, &install_args);
    run_command(
        app,
        log_buffers,
        &binding.path,
        &project_dir,
        process_path,
        &program,
        &args,
        "安装依赖",
    )
    .await?;

    // 2. 执行构建脚本
    emit_progress(app, &binding.path, "building", 40);
    let build_script = binding
        .build_script
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("build")
        .to_string();
    let build_arg_refs = ["run", build_script.as_str()];
    let (program, args) = pm_command(pm, &pinned, use_corepack, &build_arg_refs);
    run_command(
        app,
        log_buffers,
        &binding.path,
        &project_dir,
        process_path,
        &program,
        &args,
        "执行构建",
    )
    .await?;

    // 3. 组装暂存目录并压缩
    emit_progress(app, &binding.path, "packaging", 60);
    let staging = std::env::temp_dir().join(format!(
        "nodepilot-package-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_millis()
    ));
    fs::create_dir_all(&staging).map_err(|e| AppError::Io(e.to_string()))?;

    let result = assemble_and_zip(
        app,
        binding,
        nodepilot_dir,
        log_buffers,
        &project_dir,
        &staging,
        process_path,
        pm,
        &pinned,
        use_corepack,
        mode,
    )
    .await;

    let _ = fs::remove_dir_all(&staging);
    result
}

#[allow(clippy::too_many_arguments)]
async fn assemble_and_zip(
    app: &AppHandle,
    binding: &ProjectBinding,
    nodepilot_dir: &Path,
    log_buffers: &Arc<Mutex<HashMap<String, Vec<String>>>>,
    project_dir: &Path,
    staging: &Path,
    process_path: &str,
    pm: &str,
    pinned: &Option<(String, String)>,
    use_corepack: bool,
    mode: PackageMode,
) -> Result<PackageResult, AppError> {
    let output_dir = binding
        .output_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("dist");
    let build_output = project_dir.join(output_dir);
    if !build_output.is_dir() {
        return Err(AppError::NotFound(format!(
            "构建输出目录不存在: {}",
            build_output.display()
        )));
    }

    let mut native_modules = Vec::new();

    match mode {
        PackageMode::Static => {
            // 静态产物：dist 内容直接放到压缩包根目录
            copy_dir_contents(&build_output, staging).map_err(AppError::Io)?;
        }
        PackageMode::Bundle => {
            // 可部署包：构建输出 + package.json + 锁文件 + 生产依赖
            let output_rel = Path::new(output_dir);
            let dst_output = if output_rel.is_absolute() {
                staging.join(
                    output_rel
                        .file_name()
                        .map(|n| n.to_os_string())
                        .unwrap_or_else(|| "dist".into()),
                )
            } else {
                staging.join(output_rel)
            };
            copy_dir_contents(&build_output, &dst_output).map_err(AppError::Io)?;

            fs::copy(project_dir.join("package.json"), staging.join("package.json"))
                .map_err(|e| AppError::Io(e.to_string()))?;

            for name in ["pnpm-lock.yaml", "package-lock.json", "yarn.lock", ".npmrc"] {
                let src = project_dir.join(name);
                if src.is_file() {
                    fs::copy(&src, staging.join(name))
                        .map_err(|e| AppError::Io(e.to_string()))?;
                }
            }

            emit_progress(app, &binding.path, "installing_deps", 75);
            let prod_args: Vec<&str> = match pm {
                "pnpm" => vec![
                    "install",
                    "--prod",
                    "--frozen-lockfile",
                    "--node-linker=hoisted",
                ],
                "yarn" => vec!["install", "--production", "--frozen-lockfile"],
                _ => vec!["ci", "--omit=dev"],
            };
            let (program, args) = pm_command(pm, pinned, use_corepack, &prod_args);
            run_command(
                app,
                log_buffers,
                &binding.path,
                staging,
                process_path,
                &program,
                &args,
                "安装生产依赖",
            )
            .await?;

            native_modules = scan_native_modules(&staging.join("node_modules"));
        }
    }

    emit_progress(app, &binding.path, "packaging", 90);
    let packages_dir = nodepilot_dir.join("packages");
    fs::create_dir_all(&packages_dir).map_err(|e| AppError::Io(e.to_string()))?;
    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let zip_name = format!(
        "{}-{}-{}.zip",
        sanitize_name(&binding.name),
        mode.label(),
        timestamp
    );
    let zip_path = packages_dir.join(zip_name);
    zip_dir(staging, &zip_path)?;

    push_log(
        app,
        log_buffers,
        &binding.path,
        format!("[nodepilot] 打包完成: {}", zip_path.display()),
    );
    emit_progress(app, &binding.path, "done", 100);

    Ok(PackageResult {
        zip_path: zip_path.display().to_string(),
        native_modules,
    })
}

fn parse_package_manager(raw: &str) -> Option<(String, String)> {
    let (tool, rest) = raw.split_once('@')?;
    let version = rest.split('+').next().unwrap_or(rest).trim();
    if tool.is_empty() || version.is_empty() {
        return None;
    }
    Some((tool.to_string(), version.to_string()))
}

fn find_lockfile(project_dir: &Path) -> Option<&'static str> {
    ["pnpm-lock.yaml", "package-lock.json", "yarn.lock"]
        .into_iter()
        .find(|name| project_dir.join(name).exists())
}

/// 构造包管理器命令。声明了 packageManager 且 Corepack 可用时，通过 Corepack 固定版本。
fn pm_command(
    pm: &str,
    pinned: &Option<(String, String)>,
    use_corepack: bool,
    args: &[&str],
) -> (String, Vec<String>) {
    if use_corepack {
        if let Some((tool, version)) = pinned {
            let mut all = vec![format!("{tool}@{version}")];
            all.extend(args.iter().map(|s| s.to_string()));
            return ("corepack".to_string(), all);
        }
    }
    (pm.to_string(), args.iter().map(|s| s.to_string()).collect())
}

#[cfg(target_os = "windows")]
fn quote_windows_arg(arg: &str) -> String {
    if arg.is_empty() {
        "\"\"".to_string()
    } else if arg.contains([' ', '\t', '"']) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

fn build_command(
    program: &str,
    args: &[String],
    cwd: &Path,
    process_path: &str,
) -> tokio::process::Command {
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let full = std::iter::once(program.to_string())
            .chain(args.iter().cloned())
            .map(|s| quote_windows_arg(&s))
            .collect::<Vec<_>>()
            .join(" ");
        let mut c = tokio::process::Command::new("cmd");
        c.args(["/C", &full]);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = tokio::process::Command::new(program);
        c.args(args);
        c
    };

    cmd.current_dir(cwd)
        .env("PATH", process_path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x0800_0000);
    }

    cmd
}

#[allow(clippy::too_many_arguments)]
async fn run_command(
    app: &AppHandle,
    log_buffers: &Arc<Mutex<HashMap<String, Vec<String>>>>,
    log_path: &str,
    cwd: &Path,
    process_path: &str,
    program: &str,
    args: &[String],
    step: &str,
) -> Result<(), AppError> {
    push_log(
        app,
        log_buffers,
        log_path,
        format!("[nodepilot] {}: {} {}", step, program, args.join(" ")),
    );

    let mut cmd = build_command(program, args, cwd, process_path);
    let mut child = cmd.spawn().map_err(|e| {
        push_log(
            app,
            log_buffers,
            log_path,
            format!("[nodepilot] {} 启动失败: {e}", step),
        );
        AppError::Io(format!("{step}启动失败: {e}"))
    })?;

    let tail = Arc::new(Mutex::new(Vec::<String>::new()));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_task = stdout.map(|s| {
        pump_output(
            s,
            AppHandle::clone(app),
            Arc::clone(log_buffers),
            log_path.to_string(),
            Arc::clone(&tail),
        )
    });
    let err_task = stderr.map(|s| {
        pump_output(
            s,
            AppHandle::clone(app),
            Arc::clone(log_buffers),
            log_path.to_string(),
            Arc::clone(&tail),
        )
    });

    match (out_task, err_task) {
        (Some(a), Some(b)) => {
            let _ = tokio::join!(a, b);
        }
        (Some(a), None) => {
            let _ = a.await;
        }
        (None, Some(b)) => {
            let _ = b.await;
        }
        (None, None) => {}
    }

    let status = child
        .wait()
        .await
        .map_err(|e| AppError::Io(format!("{step}等待进程失败: {e}")))?;
    if !status.success() {
        let tail_lines = tail.lock().unwrap().clone();
        let detail = if tail_lines.is_empty() {
            String::new()
        } else {
            format!("：{}", tail_lines.join(" | "))
        };
        return Err(AppError::Io(format!("{step}失败{detail}")));
    }
    Ok(())
}

async fn pump_output<R: AsyncRead + Unpin>(
    reader: R,
    app: AppHandle,
    log_buffers: Arc<Mutex<HashMap<String, Vec<String>>>>,
    log_path: String,
    tail: Arc<Mutex<Vec<String>>>,
) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim_end().to_string();
        if trimmed.is_empty() {
            continue;
        }
        push_log(&app, &log_buffers, &log_path, trimmed.clone());
        let mut t = tail.lock().unwrap();
        if t.len() >= 10 {
            t.remove(0);
        }
        t.push(trimmed);
    }
}

fn copy_dir_contents(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let mut visited = HashSet::new();
    copy_dir_recursive(src, src, dst, &mut visited)
}

fn copy_dir_recursive(
    base: &Path,
    dir: &Path,
    dst_root: &Path,
    visited: &mut HashSet<PathBuf>,
) -> Result<(), String> {
    // 跟随符号链接并用 canonicalize 防止目录循环
    if let Ok(canon) = fs::canonicalize(dir) {
        if !visited.insert(canon) {
            return Ok(());
        }
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        let rel = match path.strip_prefix(base) {
            Ok(r) => r.to_path_buf(),
            Err(_) => continue,
        };
        let target = dst_root.join(rel);
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            copy_dir_recursive(base, &path, dst_root, visited)?;
        } else if meta.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::copy(&path, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn collect_files(root: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut files = Vec::new();
    let mut visited = HashSet::new();
    collect_files_recursive(root, root, &mut visited, &mut files)?;
    files.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(files)
}

fn collect_files_recursive(
    base: &Path,
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), String> {
    if let Ok(canon) = fs::canonicalize(dir) {
        if !visited.insert(canon) {
            return Ok(());
        }
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for path in entries {
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.is_dir() {
            collect_files_recursive(base, &path, visited, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(base)
                .map(|r| r.to_path_buf())
                .unwrap_or_else(|_| path.clone());
            out.push((path, rel));
        }
    }
    Ok(())
}

fn zip_dir(src: &Path, dest: &Path) -> Result<(), AppError> {
    let files = collect_files(src).map_err(AppError::Io)?;
    let file = fs::File::create(dest).map_err(|e| AppError::Io(e.to_string()))?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    for (abs, rel) in files {
        let name = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        writer
            .start_file(name, options)
            .map_err(|e| AppError::Io(e.to_string()))?;
        let mut f = fs::File::open(&abs).map_err(|e| AppError::Io(e.to_string()))?;
        std::io::copy(&mut f, &mut writer).map_err(|e| AppError::Io(e.to_string()))?;
    }

    writer.finish().map_err(|e| AppError::Io(e.to_string()))?;
    Ok(())
}

fn scan_native_modules(node_modules: &Path) -> Vec<String> {
    if !node_modules.is_dir() {
        return Vec::new();
    }
    let Ok(files) = collect_files(node_modules) else {
        return Vec::new();
    };
    files
        .into_iter()
        .filter(|(_, rel)| rel.extension().map(|e| e == "node").unwrap_or(false))
        .take(100)
        .map(|(_, rel)| {
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

fn sanitize_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_whitespace() || "/\\:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-');
    if trimmed.is_empty() {
        "project".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_package_manager_variants() {
        assert_eq!(
            parse_package_manager("pnpm@9.1.0"),
            Some(("pnpm".to_string(), "9.1.0".to_string()))
        );
        assert_eq!(
            parse_package_manager("pnpm@9.1.0+sha512.abc"),
            Some(("pnpm".to_string(), "9.1.0".to_string()))
        );
        assert_eq!(parse_package_manager("not-a-pin"), None);
        assert_eq!(parse_package_manager("@9.0.0"), None);
    }

    #[test]
    fn sanitize_name_replaces_illegal_chars() {
        assert_eq!(sanitize_name("my project/v1"), "my-project-v1");
        assert_eq!(sanitize_name("   "), "project");
    }

    #[test]
    fn pm_command_uses_corepack_when_pinned() {
        let pinned = Some(("pnpm".to_string(), "9.1.0".to_string()));
        let (program, args) = pm_command("pnpm", &pinned, true, &["install"]);
        assert_eq!(program, "corepack");
        assert_eq!(args, vec!["pnpm@9.1.0", "install"]);

        let (program, args) = pm_command("pnpm", &pinned, false, &["install"]);
        assert_eq!(program, "pnpm");
        assert_eq!(args, vec!["install"]);
    }

    #[test]
    fn zip_dir_packs_real_files() {
        let base = std::env::temp_dir().join(format!(
            "nodepilot-zip-test-{}-{}",
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let src = base.join("src");
        fs::create_dir_all(src.join("dist")).unwrap();
        fs::write(src.join("dist/index.html"), "hello").unwrap();
        fs::write(src.join("package.json"), "{}").unwrap();

        let dest = base.join("out.zip");
        zip_dir(&src, &dest).unwrap();

        let file = fs::File::open(&dest).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["dist/index.html", "package.json"]);

        let _ = fs::remove_dir_all(&base);
    }
}
