# Garnet FAS — Project Rules

## Repository Quality Standard

Treat Garnet FAS as a public software project. Every update should make the project easier to understand, safer to use, more accurate, and easier to maintain. Aim for a polished result every time; do not chase a score by adding unnecessary features or rewriting working code.

These rules apply to every change, including code, the Android app, documentation, tests, configuration, release notes, and packaging.

### 1. Understand Before Editing

- Read this file and the relevant project files before making changes.
- Check the current branch, latest commit, release, and version numbers before describing the project as current.
- Identify which parts of the project the task affects. Do not make unrelated changes.
- Follow existing project structure and naming unless there is a clear reason to improve them.
- Do not guess how a feature works. Trace it to the source code or reliable test/device evidence.

### 2. Write for the Right Reader

Keep the repository easy to navigate for three audiences:

- **Users:** People who want to install Garnet FAS, understand its features, use the app, or solve a problem.
- **Developers:** People who build, test, or contribute to the project.
- **Technical reviewers:** People who need exact implementation details, system interfaces, test evidence, or historical findings.

Use plain, everyday English in user-facing content. Explain what a feature does and why it matters before mentioning how it is implemented.

Avoid unexplained acronyms, long strings of code names, internal file paths, and dense technical wording in the README, FAQ, installation guide, app labels, and release summaries. Keep necessary technical terms, but explain them briefly the first time they appear.

Do not make technical documents less accurate just to make them shorter. Keep detailed implementation notes in the appropriate developer or reference document.

### 3. Keep User-Facing Content Clear

- Make the README answer these questions quickly: What is Garnet FAS? Which device and software does it support? What can it do? What is verified? How do I install it? Where can I get help?
- Put the most important information first. Use clear headings, short paragraphs, and small tables or lists only when they improve understanding.
- Keep installation steps in the order a user performs them. Put internal paths, migration mechanics, and debugging commands in an advanced section or technical reference.
- In the app, use labels that describe the user's task or the feature's result. Do not expose internal implementation names as the main label.
- Explain warnings, disabled controls, and error states in plain language. Tell users what happened and what safe action they can take.
- Use the same name for the same setting or feature across the app, README, guides, and release notes.
- Avoid marketing hype, filler, repeated explanations, and claims that Garnet FAS will always increase FPS or improve every device.

### 4. Keep Technical Information Accurate

- Treat source code and current tests as the primary evidence for what the current version does.
- Keep implementation details, configuration keys, system paths, commands, and supported-device requirements exact where they matter.
- Do not call a feature complete just because a helper, UI control, or partial implementation exists.
- Do not describe a feature as live, working, safe, or device-verified unless the available evidence supports that exact claim.
- Never hide a known limitation or failed check to make a release look better.
- Clearly distinguish these evidence levels:
  - **Implemented:** The feature exists in the current source.
  - **Automated-tested:** A test runs and checks the behavior.
  - **Mock-tested:** The behavior was tested with simulated data or a test environment, not on the phone.
  - **Device-tested:** The stated behavior was actually checked on the supported physical device.
  - **Pending:** The required test has not been completed.
  - **Unsupported or locked:** The feature is intentionally unavailable.
- State the device, Android version, kernel, app/module version, mode, and test conditions when they affect a result.
- Do not treat a short test, synthetic result, old benchmark, or Monitor Only check as proof of live gameplay performance.

### 5. Keep Versions and Documents in Sync

Before changing version-related content, identify the intended release version and check the actual version sources. Do not invent or assume a version.

When a release version changes, review all affected locations, including:
- `module/module.prop`
- `engine/Cargo.toml`
- `android/app/build.gradle.kts`
- `README.md`
- `CHANGELOG.md`
- Installation and validation guides
- Release scripts, package names, manifests, and GitHub Release notes

Not every component must always have the same version. If Engine, Manager, and KernelSU module versions differ by design, state each one accurately. Do not change version numbers merely to make them look consistent.

For every documentation update:
- Check whether the document describes the current release or an older one.
- Update related pages when the same behavior, requirement, or setting is described in more than one place.
- Check links, file names, commands, menu labels, and release assets. They must exist and match the current project.
- Do not leave old instructions presented as current instructions.

### 6. Handle Historical Records Properly

- Keep useful audit reports, old release notes, test results, and engineering history. They provide traceability.
- Clearly mark older-version documents as **Historical** near the top. State the version and date they describe, and warn readers not to use them as instructions for the current release.
- Keep current user guides separate from old audits and implementation notes. Use a clearly named archive folder when moving old documents, and update every link affected by the move.
- Never silently rewrite historical results to match newer behavior.
- Preserve raw benchmark data and the historical contents of `BENCHMARKS.md` unless the user explicitly asks to change them.
- If old findings are no longer true, add a dated correction or current-status note. Do not erase the original finding.

### 7. Keep the Repository Organized

- Keep one clear source of truth for each important topic. Link to it instead of copying long explanations into several files.
- Keep the README as the entry point, not as a copy of every technical document.
- Keep user guides, developer guides, technical references, audits, and historical records clearly separated.
- Use descriptive, consistent file names and headings.
- Remove duplicate, abandoned, or misleading documents only after checking their links and history. Do not delete useful evidence just to reduce file count.
- Do not add generated builds, temporary files, private logs, secrets, tokens, signing keys, or unrelated artifacts to Git.
- Never include private device data or credentials in examples, screenshots, reports, or release archives.

### 8. Protect the Project's Safety and Identity

- Garnet FAS is a **100% standalone** project in current releases. Do not add a runtime dependency on another performance module or describe a removed integration as current.
- Old companion-app or coexistence references may remain only in clearly marked historical documents when they are necessary to explain past versions. Do not present them as current setup requirements or supported integrations.
- Preserve the project's safety boundaries and safe defaults. Do not weaken thermal protection, recovery, permission checks, or failure handling to make a feature appear more powerful.
- Do not claim a setting is restored unless the code verifies the restoration or the required device check confirms it.
- Do not expose secrets, authentication tokens, private logs, or personal data.

### 9. Required Review Before Finishing

Before calling any update complete:

1. Review the full change, not just the lines that were edited.
2. Check spelling, grammar, clarity, naming, formatting, and consistency with related files.
3. Check that user-facing explanations are understandable without reading the source code.
4. Check that technical statements match the current implementation and evidence.
5. Check version numbers, links, commands, paths, screenshots, and release filenames affected by the change.
6. Run the relevant formatting, tests, build, and packaging checks available for the task.
7. Review the final diff for unrelated edits, accidental deletions, generated files, and private data.
8. Report what changed, what checks passed or failed, and what still needs real-device testing.

Never say a test, build, device check, commit, push, or release succeeded unless it actually completed and the result was checked. If a check cannot be run, say so plainly and explain what remains unverified.

### 10. Keep Updates Focused

- Make the smallest complete change that solves the task.
- Do not refactor unrelated code or rewrite stable documentation without a clear benefit.
- Do not add features, dependencies, settings, or extra documents just to make an update look substantial.
- Prefer simple solutions that are easy for the next developer to understand.
- Keep progress summaries and final reports brief, factual, and easy to scan.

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

## Keeping the Changelog Up to Date

- Update `CHANGELOG.md` after every meaningful code, app, config, doc, test, or packaging change — not just major releases.
- Put work that has not been released yet under **`## Unreleased`**. Never describe unreleased work as already published.
- Use only the headings that apply: **Added**, **Changed**, **Fixed**, **Improved**, **Removed**, **Security & Safety**, **Documentation**, and **Testing**.
- Explain each bug fix clearly: say what went wrong and how it was fixed. Avoid vague notes like "fixed various bugs" or "minor fixes."
- Put plain English first so users understand the impact, and add short technical details only when needed.
- Never invent features, fixes, dates, or test results, and never rewrite past published releases unless correcting a proven mistake with clear evidence.
- Before finishing an update, check the full change list to make sure `CHANGELOG.md` matches what actually changed.
