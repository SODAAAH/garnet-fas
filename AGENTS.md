# Garnet FAS — Project Rules

## Documentation Style
- Keep all documentation (`README.md`, `CHANGELOG.md`, `docs/*.md`, release notes, inline doc comments, and summaries) **simple, concise, beginner-friendly, and professional**.
- In user-facing docs (`README.md`, `CHANGELOG.md`, release notes), use plain English explaining what changed for the user—avoid walls of internal code identifiers, file paths, and jargon.
- Lead with facts, tables, and short bullet points. Avoid filler, hype, or repetition.
- State exact behavior, verified results, and known limits plainly.
- Preserve historical benchmark data (`BENCHMARKS.md`) unchanged.

### Automatic GitHub Release Trigger

Whenever the user explicitly says **"Release the update to GitHub"** or an equivalent release command:

1. Read and activate `.agents/skills/github-release/SKILL.md`.
2. Execute its complete Repository Synchronization and Release Workflow.
3. Synchronize source, README, FAQ, documentation, changelog, versions, tests, and release artifacts.
4. Run required validation.
5. Commit and push the intended changes.
6. Publish a versioned tag and GitHub Release when ready.
7. Verify the remote GitHub state.

The trigger is authorization for the complete release workflow, subject to repository permissions and the skill's safety requirements.

Do not merely explain how to release or ask the user to repeat the same instructions.

Never claim a successful release until the remote repository is verified.

## Updating Project Rules
- Whenever the user says **"update the project rule"** (or asks to change the rules), write the update in **plain, everyday English**.
- Avoid heavy technical jargon, code terms, and complicated wording so the rules are easy to read and understand.
- Keep each rule short and direct—just say what to do clearly.
- When confirming the change, summarize what was updated in simple, non-technical words.

## Standalone Positioning
- Garnet FAS is a **100% standalone** project.
- Never mention old companion apps or coexistence tools anywhere in the README, FAQ, docs, release notes, or app screens.
