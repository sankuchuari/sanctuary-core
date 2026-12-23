# Sanctuary Core License Agreement & Terms of Use

> **Please read this agreement in full and scroll to the bottom before continuing installation. By installing, copying, running, or otherwise using Sanctuary Core, you acknowledge that you have fully understood and agree to be bound by all terms of this agreement.**

## 1. Open-Source Software License (BSD-3-Clause)

**Sanctuary Core (Copyright © 2026 Sankuchuari) is released under the BSD-3-Clause License.** The full original license text is provided in the `LICENSE` file in the installation package and repository root. Subject to all of the following conditions, you may freely use, copy, modify, merge, and redistribute this software (in source or binary form, for both non-commercial and commercial purposes):

1. **Source Redistribution**: **Redistributions of source code must retain the original copyright notice, this list of conditions, and the disclaimer.**
2. **Binary Redistribution**: **Redistributions in binary form must reproduce the original copyright notice, this list of conditions, and the disclaimer in the documentation and/or other materials provided with the distribution.**
3. **No Unauthorized Endorsement**: **Neither the name of the copyright holder (Sankuchuari) nor the names of its contributors may be used to endorse or promote products, services, or projects derived from this software without specific prior written permission.**

## 2. General Usage Notes

1. **Self-Hosting & Legal Compliance**: Sanctuary Core is a local, self-hosted personal space and blogging application. **All site data, media files, and databases are stored on devices or servers that you manage.** When deploying publicly, serving web traffic, streaming live video, or publishing content, **you are solely responsible for complying with all applicable laws and regulations in your jurisdiction and your server's jurisdiction** (including copyright, network security, and privacy obligations).
2. **Secrets & Account Security**: **Always replace the default placeholder `owner_secret` with a high-entropy random string and set a strong owner password upon initial deployment.** When enabling HTTPS, safeguard your TLS certificate and private key files, and **never commit or share a `setting.json` containing plaintext secrets, tokens, or third-party credentials**.
3. **Privacy & Local Credentials**: **This software never uploads your personal accounts, passwords, tokens, databases, or private data to the developer or any unknown online server.** When you opt in to X (Twitter) sync, Qzone sync, or Supabase-based X login, the application only establishes necessary connections between your local machine and the target platform. **If you have any concern about storing third-party credentials in your local configuration, simply skip those fields and disable the corresponding sync features.**
4. **Backups & Irreversible Operations**: Back up your persistent data directory and SQLite databases (`sanctuary.db` and `zone_content.db`) regularly. **Performing a permanent delete from the Album Trash or checking "Remove user data" during uninstallation permanently deletes the associated data and media files and cannot be undone.**
5. **Third-Party Runtime Dependencies**: Optional features such as video thumbnail generation, live remuxing, and Qzone sync rely on locally installed `ffmpeg` or `Chrome/Chromium`, each governed by its own respective license.

## 3. Disclaimer of Warranty & Liability

1. **"AS IS" Provision**: **This software is provided "AS IS", without warranty of any kind, express or implied, including but not limited to the warranties of merchantability, fitness for a particular purpose, non-infringement, continuous availability, or freedom from defects.**
2. **Limitation of Liability**: **In no event shall the copyright holder or contributors be liable for any direct, indirect, incidental, special, or consequential damages (including but not limited to data loss, service interruption, bandwidth charges, or business loss) arising from usage, misconfiguration, hardware failure, power loss, network attacks, system upgrades, software bugs, or lack of backups.**
3. **Third-Party API & Account Risk**: Enabling X sync, Qzone sync, or Supabase authentication is entirely voluntary. **Any sync failure, account restriction, or suspension caused by third-party API changes, anti-bot policies, network restrictions, or terms-of-service violations is solely the user's responsibility.**
4. **Content Responsibility**: **All intellectual property rights and legal responsibilities for text, images, audio, video, live streams, and visitor comments published or synced through this software belong exclusively to the respective publishers and site operators.**

## 4. Reporting Issues & Support Workflow

If you encounter a crash, bug, sync failure, or want to suggest an improvement, please follow these steps:

1. **Locate the Latest Runtime Log**:
   - **Option 1 (Recommended)**: Open Sanctuary Core, go to **About → Submit Feedback**, and click **View Logs** to open the log folder containing the latest `YYYY-MM-DD-HH-MM-SS.log`.
   - **Option 2 (Manual)**: Check the standard log directory for your OS:
     - macOS: `~/Library/Logs/Sanctuary/`
     - Windows: `C:\Users\<Username>\AppData\Local\Sanctuary\Logs\`
     - Linux: `~/.local/state/Sanctuary/`
2. **Sanitize Logs Before Sharing (Required)**:
   - **Remove or redact sensitive credentials before uploading logs or screenshots**, including `owner_secret`, `live_stream_key`, `x_bearer_token`, `qq_password`, `supabase_publishable_key`, and any private IP addresses or domains.
3. **Open an Issue on GitHub**:
   - Click **Submit Feedback** or visit: `https://github.com/sankuchuari/sanctuary-core/issues/new`.
   - Search existing issues first to avoid duplicates.
4. **Include Standard Diagnostic Details**:
   - **Environment**: OS & version (e.g. macOS 15 / Windows 11 / Arch Linux), Sanctuary Core version, reverse proxy / HTTPS status.
   - **Symptom**: Expected vs. actual behavior, plus screenshots for UI issues.
   - **Steps to Reproduce**: Minimal numbered steps (1, 2, 3) to reproduce reliably.
   - **Log Attachment**: The sanitized `.log` file or timestamped error excerpt.
5. **Triage Priority**:
   - Maintainers prioritize issues in the order: **Crashes / Security → Core Functionality → Streaming / Sync Compatibility → UX Improvements & New Features**.
