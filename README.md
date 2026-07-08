# knota-dev

`knota-dev` is the development scaffold CLI for Knota projects.

It is intentionally kept outside `knota-fold` so the backend crate can be
published and released without carrying development scaffolding code.

## Usage

```powershell
cargo run -- new my-knota-app
cargo run -- new my-knota-app --root J:\tmp
cargo run -- new my-knota-app --branch main
cargo run -- new my-knota-app --offline
cargo run -- doctor J:\tmp\my-knota-app
```

Generated projects contain:

- `knota-fold/` and `knota-studio/` downloaded from GitHub archives
- a short project `README.md`

Docker Compose files live in `knota-fold/docker/`; `knota-dev` does not maintain
a second copy of compose configuration.
The environment template also lives in `knota-fold/docker/.env.example`.
`knota-dev` rewrites that file with per-project random secrets.

The project name is the directory name passed to `new`. `knota-dev new my-app`
creates `./my-app/` in the current directory by default. Pass `--root <dir>` to
create it under another directory, for example `--root J:\tmp`. The CLI uses the
project directory name as the display name and Docker Compose project name.

By default, `new` downloads the latest tag archive for each repository. If a
repository has no tag, or the tag archive cannot be downloaded, it falls back to
the configured branch, which defaults to `main`. GitHub source archives do not
contain a `.git` directory.

Use `--offline` to generate placeholder directories without network access.

Copy `knota-fold/docker/.env.example` to `knota-fold/docker/.env` before
starting services.
