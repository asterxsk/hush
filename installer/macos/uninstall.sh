#!/bin/bash
set -euo pipefail

echo "Uninstalling Hush..."

# 1. Stop any running instance
if pgrep -x "hush" >/dev/null 2>&1; then
    pkill -TERM -x "hush" >/dev/null 2>&1 || true
    sleep 0.5
    pkill -KILL -x "hush" >/dev/null 2>&1 || true
fi

# 2. Remove LaunchAgent autostart entry
LAUNCH_AGENT="$HOME/Library/LaunchAgents/com.hush.dictation.plist"
if [ -f "$LAUNCH_AGENT" ]; then
    launchctl unload "$LAUNCH_AGENT" >/dev/null 2>&1 || true
    rm -f "$LAUNCH_AGENT"
fi

# 3. Remove Hush.app bundle
for APP_PATH in "/Applications/Hush.app" "$HOME/Applications/Hush.app"; do
    if [ -d "$APP_PATH" ]; then
        echo "Removing $APP_PATH"
        rm -rf "$APP_PATH" 2>/dev/null || sudo rm -rf "$APP_PATH"
    fi
done

# 4. Remove WebView cache
rm -rf "$HOME/Library/Caches/Hush" >/dev/null 2>&1 || true

# 5. Optionally remove models, settings, logs, and history
APP_DATA="$HOME/Library/Application Support/hush"
APP_LOGS="$HOME/Library/Logs/Hush"
if [ -d "$APP_DATA" ] || [ -d "$APP_LOGS" ]; then
    read -r -p "Also remove Hush models, settings, logs, and dictation history? [y/N] " REPLY
    case "$REPLY" in
        [yY][eE][sS]|[yY])
            rm -rf "$APP_DATA" "$APP_LOGS"
            echo "Removed user data and models."
            ;;
        *)
            echo "Kept user data in: $APP_DATA"
            ;;
    esac
fi

# 6. Forget package receipt if installed via .pkg
pkgutil --forget com.hush.dictation.pkg >/dev/null 2>&1 || sudo pkgutil --forget com.hush.dictation.pkg >/dev/null 2>&1 || true

echo "Hush has been uninstalled."
