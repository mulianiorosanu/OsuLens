# DanLens Project Conventions

## Commit Messages
Use **Conventional Commits** for all commit messages and suggested commits in this repository:

- Format: `<type>(<optional-scope>): <concise imperative summary>` (add `!` before `:` for breaking changes).
- Release-note grouping in `.github/workflows/release.yml`:
  - **Added:** `feat`, `add`
  - **Fixed:** `fix`
  - **Changed:** `perf`, `refactor`, `style`, `docs`, `build`, `ci`, `test`, `chore`, `revert`
- Include a short scope when helpful (e.g. `feat(ms-dan): ...`, `fix(backdrop): ...`, `docs(readme): ...`, `ci(release): ...`).
- Keep descriptions lowercase, imperative, and without a trailing period.
