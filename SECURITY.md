# Security Policy

## Supported Versions

Security fixes are applied to the latest release on the `main` branch.

| Version | Supported |
| --- | --- |
| `0.1.x` (latest) | :white_check_mark: |

## Privacy & Local Execution

Hush is designed to run speech-to-text inference 100% locally. Network requests are only made when you explicitly download a speech model (e.g., from Hugging Face), and bundled/recommended models are verified with SHA-256 checksums.

## Reporting a Vulnerability

Please **do not** report security vulnerabilities through public GitHub issues.

Instead, report vulnerabilities privately via **GitHub Security Advisories**:
- Go to the **Security** tab of `asterxsk/hush` and click **Report a vulnerability**.

Please include:
- Affected OS, architecture, and Hush version
- Steps to reproduce or proof-of-concept details
- Potential impact and any suggested mitigation

You can expect an initial acknowledgement within a few days and coordinated disclosure once a fix is ready.
