#!/bin/sh
# Writes the configuration of Alertmanager from the settings ALERT_* and starts it.
# Alertmanager itself does not read settings from the environment. Without a
# destination the alerts are only shown at http://localhost:9093.
set -eu
umask 077
directory=/alertmanager/config
mkdir -p "$directory"

fail() { echo "alertmanager: $1" >&2; exit 1; }
# As text in single quotes, whatever is in it.
quoted() { printf "'%s'" "$(printf '%s' "$1" | tr -d '\r\n' | sed "s/'/''/g")"; }

{
    echo "route:"
    echo "  receiver: operator"
    echo "  group_by: [alertname, job, shard]"
    echo "  group_wait: 30s"
    echo "  group_interval: 2m"
    echo "  repeat_interval: 4h"
    echo "inhibit_rules:"
    echo "  # A service that is gone needs no second message about what it does not do."
    echo "  - source_matchers: [alertname = ServiceDown]"
    echo "    target_matchers: [alertname =~ \"ServiceNotReady|DependencyDown|LoopStopped|InstanceMissing\"]"
    echo "    equal: [job]"
    echo "receivers:"
    echo "  - name: operator"
    if [ -n "${ALERT_WEBHOOK_URL:-}" ]; then
        printf '%s' "$ALERT_WEBHOOK_URL" > "$directory/webhook-url"
        echo "    webhook_configs:"
        echo "      - url_file: $directory/webhook-url"
        echo "        send_resolved: true"
    fi
    if [ -n "${ALERT_EMAIL_TO:-}" ]; then
        [ -n "${ALERT_SMTP_HOST:-}" ] || fail "ALERT_EMAIL_TO needs ALERT_SMTP_HOST, as host:port"
        [ -n "${ALERT_EMAIL_FROM:-}" ] || fail "ALERT_EMAIL_TO needs ALERT_EMAIL_FROM"
        echo "    email_configs:"
        echo "      - to: $(quoted "$ALERT_EMAIL_TO")"
        echo "        from: $(quoted "$ALERT_EMAIL_FROM")"
        echo "        smarthost: $(quoted "$ALERT_SMTP_HOST")"
        echo "        send_resolved: true"
        if [ -n "${ALERT_SMTP_USERNAME:-}" ]; then
            printf '%s' "${ALERT_SMTP_PASSWORD:-}" > "$directory/smtp-password"
            echo "        auth_username: $(quoted "$ALERT_SMTP_USERNAME")"
            echo "        auth_password_file: $directory/smtp-password"
        fi
    fi
} > "$directory/alertmanager.yml"

[ -n "${ALERT_WEBHOOK_URL:-}${ALERT_EMAIL_TO:-}" ] ||
    echo "alertmanager: neither ALERT_WEBHOOK_URL nor ALERT_EMAIL_TO is set, so nobody is told about alerts" >&2

exec /bin/alertmanager --config.file="$directory/alertmanager.yml" --storage.path=/alertmanager \
    --cluster.listen-address=
