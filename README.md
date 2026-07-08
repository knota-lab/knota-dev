# knota-dev

`knota-dev` is the development scaffold CLI for Knota projects.

It is intentionally kept outside `knota-fold` so the backend crate can be
published and released without carrying development scaffolding code.

## Usage

```powershell
cargo run -- new J:\tmp\my-knota-app
cargo run -- new J:\tmp\my-knota-app --branch main
cargo run -- new J:\tmp\my-knota-app --offline
cargo run -- doctor J:\tmp\my-knota-app
```

Generated projects contain:

- `.env.example` with random local secrets
- `docker/docker-compose.yml`
- `knota-fold/` and `knota-studio/` downloaded from GitHub archives
- a short project `README.md`

By default, `new` downloads the latest tag archive for each repository. If a
repository has no tag, or the tag archive cannot be downloaded, it falls back to
the configured branch, which defaults to `main`. GitHub source archives do not
contain a `.git` directory.

Use `--offline` to generate placeholder directories without network access.

Copy `.env.example` to `.env` before starting services.
