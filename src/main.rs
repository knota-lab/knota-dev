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
            let Some(project_dir) = args.next() else {
                return Err("missing project directory: `knota-dev new <project-dir>`".to_string());
            };
            let options = parse_new_options(args.collect())?;
            create_project(Path::new(&project_dir), &options)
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
  knota-dev new <project-dir> [--offline] [--branch <branch>]
  knota-dev doctor [project-dir]

This is a project scaffold CLI, not a runtime process manager. It creates a
project shell with a generated .env.example. Copy .env.example to .env and
start Docker/backend/frontend yourself."
    );
}

#[derive(Debug)]
struct NewOptions {
    offline: bool,
    fallback_branch: String,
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
            other => return Err(format!("unknown option for `new`: {other}")),
        }
    }

    Ok(NewOptions {
        offline,
        fallback_branch,
    })
}

fn create_project(project_dir: &Path, options: &NewOptions) -> Result<(), String> {
    if project_dir.exists() {
        return Err(format!(
            "target directory already exists: {}",
            project_dir.display()
        ));
    }

    fs::create_dir_all(project_dir.join("docker"))
        .map_err(|err| format!("failed to create project directories: {err}"))?;

    let env_values = generated_env_values();
    write_file(
        &project_dir.join(".env.example"),
        &render_env_example(&env_values),
    )?;
    write_file(&project_dir.join(".gitignore"), GITIGNORE)?;
    write_file(&project_dir.join("README.md"), README)?;
    write_file(
        &project_dir.join("docker").join("docker-compose.yml"),
        DOCKER_COMPOSE,
    )?;

    let installs = if options.offline {
        create_offline_placeholders(project_dir)?;
        Vec::new()
    } else {
        install_template_repos(project_dir, &options.fallback_branch)?
    };

    println!("created project {}", project_dir.display());
    for install in installs {
        println!(
            "installed {} into {} from {}",
            install.repo, install.target_dir, install.source
        );
    }
    if options.offline {
        println!("created offline placeholders for knota-fold and knota-studio");
    }
    println!("generated random local secrets in .env.example");
    println!("next:");
    println!("  cd {}", project_dir.display());
    println!("  cp .env.example .env");
    println!("  docker compose --env-file .env -f docker/docker-compose.yml up -d");
    Ok(())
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

    let env_example = project_dir.join(".env.example");
    if env_example.is_file() {
        let env_values = read_env_file(&env_example)?;
        if let Err(err) = reject_weak_env_values(".env.example", &env_values) {
            failed = true;
            println!("FAIL {err}");
        } else {
            println!("OK   .env.example has no known weak default values");
        }
    } else {
        println!("WARN .env.example not found");
    }

    let env_file = project_dir.join(".env");
    if env_file.is_file() {
        let env_values = read_env_file(&env_file)?;
        if let Err(err) = reject_weak_env_values(".env", &env_values) {
            failed = true;
            println!("FAIL {err}");
        } else {
            println!("OK   .env has no known weak default values");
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

fn generated_env_values() -> BTreeMap<&'static str, String> {
    let postgres_password = random_base64url(32);
    let redis_password = random_base64url(32);

    BTreeMap::from([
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

fn render_env_example(values: &BTreeMap<&str, String>) -> String {
    let mut out = String::new();
    out.push_str("# Generated by knota-dev. Copy this file to .env before starting.\n");
    out.push_str("# Values are generated per project. Do not reuse leaked files.\n\n");
    for (key, value) in values {
        out.push_str(key);
        out.push('=');
        out.push('"');
        out.push_str(&escape_env_value(value));
        out.push_str("\"\n");
    }
    out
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
        "docker/docker-compose.yml",
        "docker/docker-compose.staging.yml",
        "docker/docker-compose.prod.yml",
        "docker-compose.yml",
    ]
    .into_iter()
    .map(|file| project_dir.join(file))
    .filter(|path| path.is_file())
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

const GITIGNORE: &str = "\
.env
.env.*
!.env.example
data/
node_modules/
target/
";

const README: &str = "\
# Knota Project

## Start

```bash
cp .env.example .env
docker compose --env-file .env -f docker/docker-compose.yml up -d
```

Place or clone `knota-fold` backend into `./knota-fold` and `knota-studio`
frontend into `./knota-studio`, then start them with their normal commands.

By default infrastructure ports bind to `127.0.0.1`. To expose them to a LAN,
edit `KNOTA_BIND_ADDR` in `.env` explicitly.
";

const BACKEND_PLACEHOLDER: &str = "\
# Backend

Place or clone the `knota-fold` backend project here.
";

const FRONTEND_PLACEHOLDER: &str = "\
# Frontend

Place or clone the `knota-studio` frontend project here.
";

const DOCKER_COMPOSE: &str = r#"name: knota-dev

services:
  db_postgres:
    image: postgres:15.8-alpine
    restart: unless-stopped
    environment:
      POSTGRES_DB: ${POSTGRES_DB:?POSTGRES_DB is required}
      POSTGRES_USER: ${POSTGRES_USER:?POSTGRES_USER is required}
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD:?POSTGRES_PASSWORD is required}
    ports:
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:5432:5432"
    volumes:
      - ${DATA_DIR:-./data/docker}/pg:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U ${POSTGRES_USER:?POSTGRES_USER is required} -d ${POSTGRES_DB:?POSTGRES_DB is required}"]
      interval: 10s
      timeout: 5s
      retries: 5
      start_period: 15s

  redis:
    image: redis:7.4.2-alpine
    restart: unless-stopped
    command: ["redis-server", "--appendonly", "yes", "--requirepass", "${REDIS_PASSWORD:?REDIS_PASSWORD is required}"]
    ports:
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:6379:6379"
    volumes:
      - ${DATA_DIR:-./data/docker}/redis:/data
    healthcheck:
      test: ["CMD-SHELL", "redis-cli -a \"$REDIS_PASSWORD\" --no-auth-warning ping | grep PONG"]
      interval: 10s
      timeout: 5s
      retries: 5
      start_period: 10s

  minio:
    image: quay.io/minio/minio:latest
    restart: unless-stopped
    command: server /data --console-address ":9001"
    environment:
      MINIO_ROOT_USER: ${S3_ACCESS_KEY:?S3_ACCESS_KEY is required}
      MINIO_ROOT_PASSWORD: ${S3_SECRET_KEY:?S3_SECRET_KEY is required}
      MINIO_REGION_NAME: ${S3_REGION:-us-east-1}
    ports:
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:9000:9000"
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:9001:9001"
    volumes:
      - ${DATA_DIR:-./data/docker}/minio:/data
    healthcheck:
      test: ["CMD", "mc", "ready", "local"]
      interval: 10s
      timeout: 5s
      retries: 5
      start_period: 15s

  minio-init:
    image: minio/mc:latest
    restart: "no"
    depends_on:
      minio:
        condition: service_healthy
    entrypoint:
      - /bin/sh
      - -ec
      - |
        mc alias set local http://minio:9000 "${S3_ACCESS_KEY:?S3_ACCESS_KEY is required}" "${S3_SECRET_KEY:?S3_SECRET_KEY is required}"
        mc mb --ignore-existing "local/${S3_BUCKET:?S3_BUCKET is required}"
        mc mb --ignore-existing "local/${S3_TEST_BUCKET:?S3_TEST_BUCKET is required}"

  qdrant:
    image: qdrant/qdrant:latest
    restart: unless-stopped
    ports:
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:6333:6333"
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:6334:6334"
    volumes:
      - ${DATA_DIR:-./data/docker}/qdrant:/qdrant/storage
    environment:
      QDRANT__SERVICE__GRPC_PORT: 6334
    healthcheck:
      test: ["CMD", "curl", "-f", "http://localhost:6333/healthz"]
      interval: 10s
      timeout: 5s
      retries: 5
      start_period: 15s

  mailpit:
    image: axllent/mailpit:latest
    restart: unless-stopped
    ports:
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:1025:1025"
      - "${KNOTA_BIND_ADDR:-127.0.0.1}:8025:8025"
"#;
