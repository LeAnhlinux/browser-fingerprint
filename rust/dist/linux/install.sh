#!/usr/bin/env bash
# Cài Browser Fingerprint Server trên Debian 12 / Ubuntu 22.04+.
set -euo pipefail
DOMAIN=""; PUBLIC_PORT=9443; SKIP_PW=0; UNINSTALL=0; PURGE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --domain) [ $# -ge 2 ] || { echo "Thiếu giá trị cho --domain" >&2; exit 2; }; DOMAIN="$2"; shift 2 ;;
    --port) [ $# -ge 2 ] || { echo "Thiếu giá trị cho --port" >&2; exit 2; }; PUBLIC_PORT="$2"; shift 2 ;;
    --skip-password) SKIP_PW=1; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --purge) PURGE=1; shift ;;
    *) echo "Tham số không hợp lệ: $1" >&2; exit 2 ;;
  esac
done
if ! [[ "$PUBLIC_PORT" =~ ^[0-9]+$ ]] || [ "$PUBLIC_PORT" -lt 1 ] || [ "$PUBLIC_PORT" -gt 65535 ]; then
  echo "--port phải là số nguyên 1..65535" >&2; exit 2
fi
if [ -n "$DOMAIN" ] && ! [[ "$DOMAIN" =~ ^[A-Za-z0-9.-]+$ ]]; then
  echo "--domain chỉ được chứa chữ, số, dấu chấm và gạch ngang" >&2; exit 2
fi
# Cổng 443 là mặc định của https: trình duyệt không gửi ":443" trong Host/Origin.
SITE="$DOMAIN:$PUBLIC_PORT"; [ "$PUBLIC_PORT" -eq 443 ] && SITE="$DOMAIN"
[ "$(id -u)" -eq 0 ] || { echo "Cần chạy bằng root (sudo)" >&2; exit 1; }
HERE="$(cd "$(dirname "$0")" && pwd)"
DATA=/var/lib/browser-fingerprint
CONF=/etc/browser-fingerprint
UNIT=/etc/systemd/system/bf-server.service
APPARMOR_PROFILE=/etc/apparmor.d/bf-chrome
CADDYFILE=/etc/caddy/Caddyfile
CADDY_SITE=/etc/caddy/bf-server.caddy
CADDY_IMPORT="import $CADDY_SITE"

if [ "$UNINSTALL" -eq 1 ]; then
  systemctl disable --now bf-server 2>/dev/null || true
  rm -f "$UNIT" /usr/local/bin/bf
  if [ -f "$APPARMOR_PROFILE" ]; then
    command -v apparmor_parser >/dev/null && apparmor_parser -R "$APPARMOR_PROFILE" 2>/dev/null || true
    rm -f "$APPARMOR_PROFILE"
  fi
  if [ -f "$CADDY_SITE" ] || { [ -f "$CADDYFILE" ] && grep -qxF "$CADDY_IMPORT" "$CADDYFILE"; }; then
    rm -f "$CADDY_SITE"
    [ -f "$CADDYFILE" ] && sed -i '\|^import /etc/caddy/bf-server.caddy$|d' "$CADDYFILE"
    if command -v caddy >/dev/null; then systemctl reload caddy 2>/dev/null || true; fi
  fi
  systemctl daemon-reload
  if [ "$PURGE" -eq 1 ]; then rm -rf /var/lib/browser-fingerprint /etc/browser-fingerprint; userdel bf 2>/dev/null || true; fi
  echo "Đã gỡ Browser Fingerprint Server."
  exit 0
fi

export DEBIAN_FRONTEND=noninteractive
apt-get update -y
ASOUND=libasound2; apt-cache show libasound2t64 >/dev/null 2>&1 && ASOUND=libasound2t64
apt-get install -y --no-install-recommends ca-certificates xz-utils curl \
  libnss3 libnspr4 libatk1.0-0 libatk-bridge2.0-0 libcups2 libdrm2 libxkbcommon0 libxcomposite1 libxdamage1 \
  libxfixes3 libxrandr2 libgbm1 libpango-1.0-0 libcairo2 "$ASOUND" libxshmfence1 libgtk-3-0 \
  fonts-liberation fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji

install -m 0755 "$HERE/bf" /usr/local/bin/bf
id bf >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin bf
install -d -m 0700 -o bf -g bf "$DATA"
install -d -m 0755 "$CONF"
if [ ! -f "$CONF/server.toml" ]; then
  PH=""; [ -n "$DOMAIN" ] && PH="$SITE"
  printf 'data_dir = "%s"\nport = 47800\npublic_host = "%s"\n' "$DATA" "$PH" > "$CONF/server.toml"
elif [ -n "$DOMAIN" ]; then
  if grep -q '^public_host *=' "$CONF/server.toml"; then
    sed -i "s|^public_host *=.*|public_host = \"$SITE\"|" "$CONF/server.toml"
  else
    printf 'public_host = "%s"\n' "$SITE" >> "$CONF/server.toml"
  fi
fi

# Ubuntu 24.04+ chặn user namespace của user thường (sandbox Chromium): cho phép đúng nhân của bf, vẫn giữ sandbox bật.
if [ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" = "1" ] && command -v apparmor_parser >/dev/null; then
  cat > "$APPARMOR_PROFILE" <<'EOF'
abi <abi/4.0>,
include <tunables/global>
profile bf-chrome /var/lib/browser-fingerprint/engines/**/chrome flags=(unconfined) {
  userns,
  include if exists <local/bf-chrome>
}
EOF
  apparmor_parser -r "$APPARMOR_PROFILE" || echo "Cảnh báo: không nạp được profile AppArmor $APPARMOR_PROFILE; nếu nhân không chạy, kiểm tra apparmor_restrict_unprivileged_userns." >&2
fi

cat > "$UNIT" <<'EOF'
[Unit]
Description=Browser Fingerprint Server
After=network-online.target
Wants=network-online.target

[Service]
User=bf
Group=bf
ExecStart=/usr/local/bin/bf server run
Restart=on-failure
RestartSec=3
KillSignal=SIGTERM
TimeoutStopSec=30
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
ReadWritePaths=/var/lib/browser-fingerprint
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
EOF
systemctl daemon-reload
systemctl enable bf-server
systemctl restart bf-server

if [ -n "$DOMAIN" ]; then
  if ! command -v caddy >/dev/null; then
    apt-get install -y debian-keyring debian-archive-keyring apt-transport-https gnupg
    curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/gpg.key' | gpg --dearmor -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
    curl -1sLf 'https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt' > /etc/apt/sources.list.d/caddy-stable.list
    apt-get update -y && apt-get install -y caddy
  fi
  # Site của ta nằm trong tệp riêng; Caddyfile chỉ import, không bị ghi đè.
  cat > "$CADDY_SITE" <<EOF
$SITE {
	reverse_proxy 127.0.0.1:47800
}
EOF
  if [ -f "$CADDYFILE" ]; then
    if ! grep -qxF "$CADDY_IMPORT" "$CADDYFILE"; then
      [ -f "$CADDYFILE.bak-bf" ] || cp -p "$CADDYFILE" "$CADDYFILE.bak-bf"
      printf '\n%s\n' "$CADDY_IMPORT" >> "$CADDYFILE"
    fi
  else
    mkdir -p /etc/caddy
    printf '%s\n' "$CADDY_IMPORT" > "$CADDYFILE"
  fi
  systemctl reload caddy || systemctl restart caddy
  IP="$(curl -fsS https://api.ipify.org || true)"
  DNS="$(getent ahostsv4 "$DOMAIN" | awk 'NR==1{print $1}' || true)"
  [ -n "$IP" ] && [ "$IP" != "$DNS" ] && echo "Cảnh báo: $DOMAIN trỏ về '$DNS', nhưng IP máy là '$IP'."
  UFW="$(ufw status 2>/dev/null || true)"
  if command -v ufw >/dev/null && grep -q "Status: active" <<<"$UFW"; then
    grep -qE "(^|[ ,])80(/tcp)?([ ,]|$)" <<<"$UFW" || echo "Cảnh báo: ufw chưa mở cổng 80 (cần cho Let's Encrypt): ufw allow 80/tcp"
    grep -qE "(^|[ ,])$PUBLIC_PORT(/tcp)?([ ,]|$)" <<<"$UFW" || echo "Cảnh báo: ufw chưa mở cổng $PUBLIC_PORT: ufw allow $PUBLIC_PORT/tcp"
  fi
fi

if [ "$SKIP_PW" -eq 0 ]; then
  echo "Đặt mật khẩu cho giao diện web:"
  runuser -u bf -- /usr/local/bin/bf server set-password
fi
echo "Xong."
echo "Token API: tệp $DATA/api-token, hoặc chạy: runuser -u bf -- bf server token --show (hoặc: sudo -u bf bf server token --show)"
[ -n "$DOMAIN" ] && echo "Giao diện web: https://$SITE" || echo "Giao diện web: ssh -L 47800:127.0.0.1:47800 <vps> rồi mở http://127.0.0.1:47800"
