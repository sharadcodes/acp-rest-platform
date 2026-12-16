# Contributing to ACP REST Platform

Thank you for your interest in contributing!

## Development Setup

### Prerequisites
- Rust toolchain (stable, 2024 edition)
- Node.js 22+ and npm (for the Astryx React UI)
- `git` CLI
- Optional: Docker & Docker Compose

### Running Locally

1. Build the Astryx React UI into `static/index.html`:
   ```bash
   cd ui
   npm ci
   npx tsc --noEmit
   npm run build
   cd ..
   ```
2. Run Rust unit tests:
   ```bash
   cargo test
   ```
3. Start the server:
   ```bash
   cargo run
   ```
   The UI and API will be available at `http://localhost:3000`.

## Pull Request Guidelines

- Keep changes focused and minimal.
- Ensure `cargo test` passes with zero warnings.
- If you modify `ui/`, run `npx tsc --noEmit && npm run build` and include the updated `static/index.html` (or note it in your PR).
- Do not commit `.env` files, tokens, or local `workspaces/` data.
- Document any new environment variables or endpoints in `README.md`.
