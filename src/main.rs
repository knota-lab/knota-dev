use std::{
    collections::BTreeMap,
    env, fs,
    fs::File,
    io::Cursor,
    path::{Path, PathBuf},
    process::ExitCode,
};

use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use serde::Deserialize;

const DEFAULT_BRANCH: &str = "main";
const GITHUB_API: &str = "https://api.github.com";
const GITHUB_WEB: &str = "https://github.com";

const TEMPLATE_REPOS: &[TemplateRepo] = &[
    TemplateRepo {
        repo: "zemelLeong/knota-fold",
        target_dir: "knota-fold",
    },
    TemplateRepo {
        repo: "zemelLeong/knota-studio",
        target_dir: "knota-studio",
    },
];

const WEAK_VALUES: &[&str] = &[
    "minioadmin",
    "knota_dev_password",
    "knota_staging_password",
    "change-me-dev-jwt-secret-base64",
    "change-me-dev-captcha-secret",
    "replace-me",
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else {
        print_usage();
        return Ok(());
    };

    match command.as_str() {
        "new" => {
            let Some(project_name) = args.next() else {
                return Err("missing project name: `knota-dev new <project-name>`".to_string());
            };
            let options = parse_new_options(args.collect())?;
            create_project(&project_name, &options)
        }
        "doctor" => {
            let dir = args
                .next()
                .map_or_else(env::current_dir, |path| Ok(PathBuf::from(path)))
                .map_err(|err| format!("failed to resolve current directory: {err}"))?;
            doctor(&dir)
        }
        "help" | "-h" | "--help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command `{other}`")),
    }
}

fn print_usage() {
    println!(
        "\
knota-dev

Usage:
  knota-dev new <project-name> [--root <dir>] [--offline] [--branch <branch>]
  knota-dev doctor [project-dir]

This is a project scaffold CLI, not a runtime process manager. It creates a
project shell and rewrites knota-fold/docker/.env.example with generated
secrets. Copy that file to knota-fold/docker/.env before starting services."
    );
}

#[derive(Debug)]
struct NewOptions {
    offline: bool,
    fallback_branch: String,
    root_dir: Option<PathBuf>,
}

#[derive(Debug)]
struct ProjectInfo {
    display_name: String,
    compose_name: String,
}

#[derive(Debug)]
struct TemplateRepo {
    repo: &'static str,
    target_dir: &'static str,
}

#[derive(Debug)]
struct TemplateInstall {
    repo: &'static str,
    target_dir: &'static str,
    source: String,
}

#[derive(Debug, Deserialize)]
struct GitHubTag {
    name: String,
}

fn parse_new_options(args: Vec<String>) -> Result<NewOptions, String> {
    let mut offline = false;
    let mut fallback_branch = DEFAULT_BRANCH.to_string();
    let mut root_dir = None;
    let mut iter = args.into_iter();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--offline" => offline = true,
            "--branch" => {
                fallback_branch = iter
                    .next()
                    .ok_or_else(|| "`--branch` requires a branch name".to_string())?;
                if fallback_branch.trim().is_empty() {
                    return Err("`--branch` cannot be empty".to_string());
                }
            }
            "--root" => {
                let dir = iter
                    .next()
                    .ok_or_else(|| "`--root` requires a directory".to_string())?;
                if dir.trim().is_empty() {
                    return Err("`--root` cannot be empty".to_string());
                }
                root_dir = Some(PathBuf::from(dir));
            }
            other => return Err(format!("unknown option for `new`: {other}")),
        }
    }

    Ok(NewOptions {
        offline,
        fallback_branch,
        root_dir,
    })
}

fn create_project(project_name: &str, options: &NewOptions) -> Result<(), String> {
    let project = resolve_project_info(project_name)?;
    let root_dir = resolve_root_dir(options)?;
    let project_dir = root_dir.join(&project.display_name);

    if project_dir.exists() {
        return Err(format!(
            "target directory already exists: {}",
            project_dir.display()
        ));
    }

    fs::create_dir_all(&project_dir)
        .map_err(|err| format!("failed to create project directory: {err}"))?;

    write_file(&project_dir.join(".gitignore"), GITIGNORE)?;
    write_file(
        &project_dir.join("README.md"),
        &render_project_readme(&project),
    )?;

    let installs = if options.offline {
        create_offline_placeholders(&project_dir)?;
        Vec::new()
    } else {
        install_template_repos(&project_dir, &options.fallback_branch)?
    };

    configure_backend_compose(&project_dir, &project)?;
    let env_generated = configure_backend_env_example(&project_dir, &project)?;

    println!(
        "created project {} ({})",
        project.display_name,
        project_dir.display()
    );
    for install in installs {
        println!(
            "installed {} into {} from {}",
            install.repo, install.target_dir, install.source
        );
    }
    if options.offline {
        println!("created offline placeholders for knota-fold and knota-studio");
    }
    if env_generated {
        println!("generated random local secrets in knota-fold/docker/.env.example");
    } else {
        println!(
            "skipped .env.example generation because backend template is unavailable in offline mode"
        );
    }
    println!("next:");
    println!("  cd {}", project_dir.display());
    if env_generated {
        println!("  cp knota-fold/docker/.env.example knota-fold/docker/.env");
        println!(
            "  docker compose --env-file knota-fold/docker/.env -f knota-fold/docker/docker-compose.yml up -d"
        );
    } else {
        println!("  place knota-fold backend into ./knota-fold, then rerun without --offline");
    }
    Ok(())
}

fn resolve_root_dir(options: &NewOptions) -> Result<PathBuf, String> {
    options.root_dir.clone().map_or_else(
        || env::current_dir().map_err(|err| format!("failed to resolve current directory: {err}")),
        |path| {
            if path.exists() && !path.is_dir() {
                Err(format!("root is not a directory: {}", path.display()))
            } else {
                Ok(path)
            }
        },
    )
}

fn resolve_project_info(project_name: &str) -> Result<ProjectInfo, String> {
    let display_name = project_name.trim().to_string();
    if display_name.is_empty() {
        return Err("project name cannot be empty".to_string());
    }
    if display_name.contains(['/', '\\']) {
        return Err(
            "project name cannot contain path separators; run the command from the parent directory"
                .to_string(),
        );
    }

    let compose_name = slugify_compose_project_name(&display_name);
    if compose_name.is_empty() {
        return Err(format!(
            "project name `{display_name}` cannot be converted to a valid compose project name; use an ASCII directory name"
        ));
    }

    Ok(ProjectInfo {
        display_name,
        compose_name,
    })
}

fn configure_backend_compose(project_dir: &Path, project: &ProjectInfo) -> Result<(), String> {
    let compose_path = project_dir
        .join("knota-fold")
        .join("docker")
        .join("docker-compose.yml");
    if !compose_path.is_file() {
        return Ok(());
    }

    let content = fs::read_to_string(&compose_path)
        .map_err(|err| format!("failed to read {}: {err}", compose_path.display()))?;
    let updated = replace_compose_name(&content, &project.compose_name);
    write_file(&compose_path, &updated)
}

fn configure_backend_env_example(
    project_dir: &Path,
    project: &ProjectInfo,
) -> Result<bool, String> {
    let env_path = project_dir
        .join("knota-fold")
        .join("docker")
        .join(".env.example");
    if !env_path.is_file() {
        return Ok(false);
    }

    let content = fs::read_to_string(&env_path)
        .map_err(|err| format!("failed to read {}: {err}", env_path.display()))?;
    let values = generated_env_values(project);
    let updated = render_env_example_from_template(&content, &values);
    write_file(&env_path, &updated)?;
    Ok(true)
}

fn replace_compose_name(content: &str, compose_name: &str) -> String {
    let mut lines = content.lines();
    let Some(first_line) = lines.next() else {
        return format!("name: {compose_name}\n");
    };

    if first_line.trim_start().starts_with("name:") {
        let rest = lines.collect::<Vec<_>>().join("\n");
        if rest.is_empty() {
            format!("name: {compose_name}\n")
        } else {
            format!("name: {compose_name}\n{rest}\n")
        }
    } else {
        format!("name: {compose_name}\n{content}")
    }
}

fn create_offline_placeholders(project_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(project_dir.join("knota-fold"))
        .map_err(|err| format!("failed to create backend directory: {err}"))?;
    fs::create_dir_all(project_dir.join("knota-studio"))
        .map_err(|err| format!("failed to create frontend directory: {err}"))?;
    write_file(
        &project_dir.join("knota-fold").join("README.md"),
        BACKEND_PLACEHOLDER,
    )?;
    write_file(
        &project_dir.join("knota-studio").join("README.md"),
        FRONTEND_PLACEHOLDER,
    )?;
    Ok(())
}

fn install_template_repos(
    project_dir: &Path,
    fallback_branch: &str,
) -> Result<Vec<TemplateInstall>, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("knota-dev")
        .build()
        .map_err(|err| format!("failed to build HTTP client: {err}"))?;
    let mut installs = Vec::new();

    for repo in TEMPLATE_REPOS {
        installs.push(install_template_repo(
            &client,
            project_dir,
            repo,
            fallback_branch,
        )?);
    }

    Ok(installs)
}

fn install_template_repo(
    client: &reqwest::blocking::Client,
    project_dir: &Path,
    repo: &TemplateRepo,
    fallback_branch: &str,
) -> Result<TemplateInstall, String> {
    if let Ok(Some(tag)) = latest_tag(client, repo.repo) {
        let url = archive_url(repo.repo, "tags", &tag);
        match download_and_extract(client, &url, &project_dir.join(repo.target_dir)) {
            Ok(()) => {
                return Ok(TemplateInstall {
                    repo: repo.repo,
                    target_dir: repo.target_dir,
                    source: format!("tag {tag}"),
                });
            }
            Err(err) => {
                eprintln!(
                    "warning: failed to download {} tag {}: {}; falling back to branch {}",
                    repo.repo, tag, err, fallback_branch
                );
            }
        }
    }

    let url = archive_url(repo.repo, "heads", fallback_branch);
    download_and_extract(client, &url, &project_dir.join(repo.target_dir)).map_err(|err| {
        format!(
            "failed to download {} from branch {}: {err}. Use `--offline` to create placeholders without network.",
            repo.repo, fallback_branch
        )
    })?;

    Ok(TemplateInstall {
        repo: repo.repo,
        target_dir: repo.target_dir,
        source: format!("branch {fallback_branch}"),
    })
}

fn latest_tag(client: &reqwest::blocking::Client, repo: &str) -> Result<Option<String>, String> {
    let url = format!("{GITHUB_API}/repos/{repo}/tags?per_page=1");
    let response = client
        .get(&url)
        .send()
        .map_err(|err| format!("failed to query latest tag for {repo}: {err}"))?;

    if !response.status().is_success() {
        return Ok(None);
    }

    let tags: Vec<GitHubTag> = response
        .json()
        .map_err(|err| format!("failed to parse latest tag response for {repo}: {err}"))?;
    Ok(tags.into_iter().next().map(|tag| tag.name))
}

fn archive_url(repo: &str, namespace: &str, name: &str) -> String {
    format!("{GITHUB_WEB}/{repo}/archive/refs/{namespace}/{name}.zip")
}

fn download_and_extract(
    client: &reqwest::blocking::Client,
    url: &str,
    target_dir: &Path,
) -> Result<(), String> {
    let response = client
        .get(url)
        .send()
        .map_err(|err| format!("request failed for {url}: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("GitHub returned HTTP {}", response.status()));
    }
    let bytes = response
        .bytes()
        .map_err(|err| format!("failed to read archive response: {err}"))?;
    extract_zip_archive(bytes.as_ref(), target_dir)
}

fn extract_zip_archive(bytes: &[u8], target_dir: &Path) -> Result<(), String> {
    let reader = Cursor::new(bytes);
    let mut archive =
        zip::ZipArchive::new(reader).map_err(|err| format!("failed to open zip archive: {err}"))?;

    fs::create_dir_all(target_dir)
        .map_err(|err| format!("failed to create {}: {err}", target_dir.display()))?;

    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|err| format!("failed to read zip entry #{index}: {err}"))?;
        let Some(enclosed_path) = file.enclosed_name() else {
            continue;
        };
        let relative_path = enclosed_path.components().skip(1).collect::<PathBuf>();
        if relative_path.as_os_str().is_empty() {
            continue;
        }
        let output_path = target_dir.join(relative_path);

        if file.is_dir() {
            fs::create_dir_all(&output_path)
                .map_err(|err| format!("failed to create {}: {err}", output_path.display()))?;
            continue;
        }

        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create {}: {err}", parent.display()))?;
        }
        let mut output = File::create(&output_path)
            .map_err(|err| format!("failed to create {}: {err}", output_path.display()))?;
        std::io::copy(&mut file, &mut output)
            .map_err(|err| format!("failed to write {}: {err}", output_path.display()))?;
    }

    Ok(())
}

fn doctor(project_dir: &Path) -> Result<(), String> {
    let mut failed = false;

    for env_path in env_files(project_dir) {
        if env_path.is_file() {
            let label = env_path.display().to_string();
            let env_values = read_env_file(&env_path)?;
            if let Err(err) = reject_weak_env_values(&label, &env_values) {
                failed = true;
                println!("FAIL {err}");
            } else {
                println!("OK   {label} has no known weak default values");
            }
        }
    }

    for compose in compose_files(project_dir) {
        let content = fs::read_to_string(&compose)
            .map_err(|err| format!("failed to read {}: {err}", compose.display()))?;
        let issues = scan_compose(&content);
        if issues.is_empty() {
            println!("OK   {}", compose.display());
        } else {
            failed = true;
            println!("FAIL {}", compose.display());
            for issue in issues {
                println!("     - {issue}");
            }
        }
    }

    if failed {
        Err("doctor found unsafe environment settings".to_string())
    } else {
        Ok(())
    }
}

fn generated_env_values(project: &ProjectInfo) -> BTreeMap<&'static str, String> {
    let postgres_password = random_base64url(32);
    let redis_password = random_base64url(32);

    BTreeMap::from([
        ("KNOTA_PROJECT_NAME", project.display_name.clone()),
        ("COMPOSE_PROJECT_NAME", project.compose_name.clone()),
        ("POSTGRES_DB", "knota_fold".to_string()),
        ("POSTGRES_USER", "knota".to_string()),
        ("POSTGRES_PASSWORD", postgres_password.clone()),
        (
            "DATABASE_URL",
            format!("postgres://knota:{postgres_password}@db_postgres:5432/knota_fold"),
        ),
        ("REDIS_PASSWORD", redis_password.clone()),
        (
            "REDIS_URL",
            format!("redis://:{redis_password}@redis:6379/0"),
        ),
        ("S3_ENDPOINT", "http://minio:9000".to_string()),
        ("S3_REGION", "us-east-1".to_string()),
        (
            "S3_BUCKET",
            format!("knota-fold-dev-{}", random_base64url(6).to_lowercase()),
        ),
        (
            "S3_TEST_BUCKET",
            format!("knota-fold-test-{}", random_base64url(6).to_lowercase()),
        ),
        ("S3_ACCESS_KEY", format!("knota_{}", random_base64url(18))),
        ("S3_SECRET_KEY", random_base64url(32)),
        ("S3_FORCE_PATH_STYLE", "true".to_string()),
        ("JWT_SECRET", random_base64(64)),
        ("CAPTCHA_SECRET_KEY", random_base64url(32)),
        ("DATA_DIR", "./data/docker".to_string()),
        ("KNOTA_BIND_ADDR", "127.0.0.1".to_string()),
        ("AUTH_REGISTRATION_ENABLED", "false".to_string()),
        ("AUTH_FORGOT_PASSWORD_ENABLED", "false".to_string()),
        ("AUTH_RESET_PASSWORD_ENABLED", "false".to_string()),
        ("AUTH_MAGIC_LINK_ENABLED", "false".to_string()),
        ("API_KEY_PUBLIC_EXCHANGE_ENABLED", "false".to_string()),
    ])
}

fn render_env_example_from_template(
    template: &str,
    values: &BTreeMap<&'static str, String>,
) -> String {
    let mut seen = BTreeMap::new();
    let mut out = String::new();

    out.push_str("# Generated by knota-dev from knota-fold/docker/.env.example.\n");
    out.push_str("# Values are generated per project. Do not reuse leaked files.\n\n");

    for line in template.lines() {
        if let Some((key, _)) = parse_env_assignment(line) {
            if let Some(value) = values.get(key) {
                out.push_str(key);
                out.push('=');
                out.push_str(&format_env_value(value));
                out.push('\n');
                seen.insert(key, true);
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }

    let missing: Vec<_> = values
        .keys()
        .filter(|key| !seen.contains_key(**key))
        .collect();
    if !missing.is_empty() {
        out.push_str("\n# --------------------------------------------------\n");
        out.push_str("# Generated by knota-dev\n");
        out.push_str("# --------------------------------------------------\n");
        for key in missing {
            if let Some(value) = values.get(key) {
                out.push_str(key);
                out.push('=');
                out.push_str(&format_env_value(value));
                out.push('\n');
            }
        }
    }

    out
}

fn parse_env_assignment(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (key, value) = trimmed.split_once('=')?;
    let key = key.trim();
    if key.is_empty()
        || !key
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
    {
        return None;
    }
    Some((key, value.trim()))
}

fn format_env_value(value: &str) -> String {
    if value.is_empty()
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '#'))
    {
        format!("\"{}\"", escape_env_value(value))
    } else {
        value.to_string()
    }
}

fn read_env_file(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    let content = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        map.insert(key.trim().to_string(), unquote(value.trim()));
    }
    Ok(map)
}

fn reject_weak_env_values(name: &str, map: &BTreeMap<String, String>) -> Result<(), String> {
    let mut weak = Vec::new();
    for (key, value) in map {
        if WEAK_VALUES
            .iter()
            .any(|weak_value| value.contains(weak_value))
        {
            weak.push(format!("{key}={value}"));
        }
    }

    if weak.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{name} contains unsafe default values: {}",
            weak.join(", ")
        ))
    }
}

fn scan_compose(content: &str) -> Vec<String> {
    let mut issues = Vec::new();
    let unsafe_patterns = [
        (
            ":-minioadmin",
            "MinIO still has a default credential fallback",
        ),
        (
            ":-knota_dev_password",
            "PostgreSQL still has a development password fallback",
        ),
        (
            ":-knota_staging_password",
            "PostgreSQL still has a staging password fallback",
        ),
        (
            "redis-server\", \"--appendonly\", \"yes\"]",
            "Redis starts without requirepass",
        ),
        ("\"5432:5432\"", "PostgreSQL is bound on all interfaces"),
        ("\"6379:6379\"", "Redis is bound on all interfaces"),
        ("\"9000:9000\"", "MinIO API is bound on all interfaces"),
        ("\"9001:9001\"", "MinIO console is bound on all interfaces"),
        ("\"6333:6333\"", "Qdrant REST is bound on all interfaces"),
        ("\"6334:6334\"", "Qdrant gRPC is bound on all interfaces"),
    ];

    for (pattern, message) in unsafe_patterns {
        if content.contains(pattern) {
            issues.push(message.to_string());
        }
    }
    issues
}

fn compose_files(project_dir: &Path) -> Vec<PathBuf> {
    [
        "knota-fold/docker/docker-compose.yml",
        "knota-fold/docker/docker-compose.staging.yml",
        "knota-fold/docker/docker-compose.prod.yml",
        "docker/docker-compose.staging.yml",
        "docker/docker-compose.prod.yml",
        "docker-compose.yml",
    ]
    .into_iter()
    .map(|file| project_dir.join(file))
    .filter(|path| path.is_file())
    .collect()
}

fn env_files(project_dir: &Path) -> Vec<PathBuf> {
    [
        "knota-fold/docker/.env.example",
        "knota-fold/docker/.env",
        ".env.example",
        ".env",
    ]
    .iter()
    .map(|file| project_dir.join(file))
    .filter(|file| file.is_file())
    .collect()
}

fn write_file(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|err| format!("failed to write {}: {err}", path.display()))
}

fn random_base64(bytes: usize) -> String {
    let mut data = vec![0_u8; bytes];
    getrandom::getrandom(&mut data).expect("OS random source unavailable");
    STANDARD.encode(data)
}

fn random_base64url(bytes: usize) -> String {
    let mut data = vec![0_u8; bytes];
    getrandom::getrandom(&mut data).expect("OS random source unavailable");
    URL_SAFE_NO_PAD.encode(data)
}

fn unquote(value: &str) -> String {
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        if (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
        {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

fn escape_env_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn slugify_compose_project_name(name: &str) -> String {
    let mut slug = String::new();
    let mut previous_dash = false;

    for ch in name.trim().chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            Some(ch.to_ascii_lowercase())
        } else if matches!(ch, '-' | '_' | ' ' | '.') {
            Some('-')
        } else {
            None
        };

        if let Some(mapped) = mapped {
            if mapped == '-' {
                if !slug.is_empty() && !previous_dash {
                    slug.push(mapped);
                    previous_dash = true;
                }
            } else {
                slug.push(mapped);
                previous_dash = false;
            }
        }
    }

    while slug.ends_with('-') {
        slug.pop();
    }

    if slug
        .chars()
        .next()
        .is_some_and(|ch| !ch.is_ascii_alphanumeric())
    {
        slug.insert_str(0, "knota-");
    }

    slug
}

const GITIGNORE: &str = "\
.env
.env.*
!.env.example
knota-fold/docker/.env
!knota-fold/docker/.env.example
data/
node_modules/
target/
";

fn render_project_readme(project: &ProjectInfo) -> String {
    format!(
        "\
# {display_name}

## Start

```bash
cp knota-fold/docker/.env.example knota-fold/docker/.env
docker compose --env-file knota-fold/docker/.env -f knota-fold/docker/docker-compose.yml up -d
```

Compose project name: `{compose_name}`.

`knota-fold` contains the Docker Compose files under `./knota-fold/docker`.
`knota-studio` contains the frontend app under `./knota-studio`.

By default infrastructure ports bind to `127.0.0.1`. To expose them to a LAN,
edit `KNOTA_BIND_ADDR` in `.env` explicitly.
",
        display_name = project.display_name,
        compose_name = project.compose_name
    )
}

const BACKEND_PLACEHOLDER: &str = "\
# Backend

Place or clone the `knota-fold` backend project here.
";

const FRONTEND_PLACEHOLDER: &str = "\
# Frontend

Place or clone the `knota-studio` frontend project here.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_compose_name_updates_existing_name() {
        let content = "name: knota-dev\n\nservices:\n  db:\n    image: postgres\n";

        let updated = replace_compose_name(content, "my-knota-app");

        assert_eq!(
            updated,
            "name: my-knota-app\n\nservices:\n  db:\n    image: postgres\n"
        );
    }

    #[test]
    fn replace_compose_name_inserts_missing_name() {
        let content = "services:\n  db:\n    image: postgres\n";

        let updated = replace_compose_name(content, "my-knota-app");

        assert_eq!(
            updated,
            "name: my-knota-app\nservices:\n  db:\n    image: postgres\n"
        );
    }

    #[test]
    fn render_env_example_from_template_replaces_known_keys_and_appends_new_keys() {
        let template = "\
POSTGRES_PASSWORD=change-me
S3_ACCESS_KEY=minioadmin
UNMANAGED_VALUE=keep-me
";
        let values = BTreeMap::from([
            ("POSTGRES_PASSWORD", "generated-db".to_string()),
            ("S3_ACCESS_KEY", "generated-s3".to_string()),
            ("COMPOSE_PROJECT_NAME", "my-knota-app".to_string()),
        ]);

        let rendered = render_env_example_from_template(template, &values);

        assert!(rendered.contains("POSTGRES_PASSWORD=generated-db\n"));
        assert!(rendered.contains("S3_ACCESS_KEY=generated-s3\n"));
        assert!(rendered.contains("UNMANAGED_VALUE=keep-me\n"));
        assert!(rendered.contains("COMPOSE_PROJECT_NAME=my-knota-app\n"));
    }
}
