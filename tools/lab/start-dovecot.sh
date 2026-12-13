#!/usr/bin/env bash
# Rootless Dovecot IMAP lab for development containers.
#
# Docker Hub and GHCR pulls are unreliable in some environments, so this script downloads the
# Ubuntu Dovecot packages with `apt-get download`, assembles a minimal root filesystem, and runs
# the real Dovecot server under proot (a ptrace-based chroot that needs no root).
#
#   tools/lab/start-dovecot.sh
#   cargo test -p corvid-core-store --test lab_imap -- --ignored
#
# Credentials: test@example.test / secret. Port 1143, plaintext loopback only. One synthetic
# message is seeded in INBOX. The download/extract tree lives in tools/lab/.dovecot (gitignored).

set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd "$SCRIPT_DIR/../.." && pwd)
LAB_DIR=${DOVECOT_LAB_DIR:-"$SCRIPT_DIR/.dovecot"}
PORT=${DOVECOT_LAB_PORT:-1143}
UID_NUM=$(id -u)
GID_NUM=$(id -g)
USER_NAME=$(id -un)
PKGS=(dovecot-core dovecot-imapd libpcre2-32-0 proot libtalloc2 libexttextcat-2.0-0 libexttextcat-data)

if [ "$UID_NUM" -eq 0 ]; then
  echo "Run this as a normal user; the lab is meant for rootless development containers." >&2
  exit 1
fi
if ! command -v apt-get >/dev/null || ! command -v dpkg-deb >/dev/null; then
  echo "This lab needs apt-get and dpkg-deb (Ubuntu/Debian)." >&2
  exit 1
fi

mkdir -p "$LAB_DIR"/{deb,root,jail,conf,run,state,mail}
rm -rf "$LAB_DIR/group"
JAIL="$LAB_DIR/jail"
ROOT="$LAB_DIR/root"

if (echo > "/dev/tcp/127.0.0.1/$PORT") >/dev/null 2>&1; then
  echo "Port $PORT is already in use; stop the other server or set DOVECOT_LAB_PORT." >&2
  exit 1
fi

# 1. Packages (cached next to the jail).
for pkg in "${PKGS[@]}"; do
  if ! compgen -G "$LAB_DIR/deb/${pkg}_*.deb" >/dev/null; then
    echo "Downloading $pkg..."
    (cd "$LAB_DIR/deb" && apt-get download "$pkg" >/dev/null)
  fi
done

# 2. Extract.
for deb in "$LAB_DIR"/deb/*.deb; do
  dpkg-deb -x "$deb" "$ROOT"
done

# 3. Minimal guest root with Dovecot's compiled paths.
rm -rf "$JAIL"
mkdir -p "$JAIL"/{usr/lib,usr/share,usr/sbin,usr/bin,usr/lib64,tmp}
cp -a "$ROOT/usr/lib/dovecot" "$JAIL/usr/lib/"
cp -a "$ROOT/usr/share/dovecot" "$JAIL/usr/share/"
cp "$ROOT/usr/sbin/dovecot" "$JAIL/usr/sbin/"
cp "$ROOT/usr/bin/doveconf" "$ROOT/usr/bin/doveadm" /usr/bin/env "$JAIL/usr/bin/"
ln -s usr/bin "$JAIL/bin"
ln -s usr/sbin "$JAIL/sbin"
ln -s usr/lib "$JAIL/lib"
ln -s usr/lib64 "$JAIL/lib64"
cp -a "$ROOT"/usr/lib/x86_64-linux-gnu/libpcre2-32.so* \
      "$ROOT"/usr/lib/x86_64-linux-gnu/libexttextcat-2.0.so* "$JAIL/usr/lib/dovecot/"
mkdir -p "$JAIL/usr/share/libexttextcat"
cp -a "$ROOT"/usr/share/libexttextcat/* "$JAIL/usr/share/libexttextcat/" 2>/dev/null || true
# Pigeonhole's settings plugin is not part of this lab and needs libdovecot-sieve.
rm -f "$JAIL/usr/lib/dovecot/modules/settings/libpigeonhole_settings.so"

# 4. Configuration. Paths use /lab, which is the bind mount of this directory inside proot.
cat > "$LAB_DIR/conf/dovecot.conf" <<EOF
dovecot_config_version = 2.4.0
dovecot_storage_version = 2.4.0
protocols = imap
listen = 127.0.0.1
base_dir = /lab/run
state_dir = /lab/state
log_path = /lab/dovecot.log
info_log_path = /lab/dovecot.log
ssl = no
auth_allow_cleartext = yes
auth_mechanisms = plain login
mail_driver = maildir
mail_home = /lab/mail/%u
mail_path = %{home}
mail_inbox_path = %{home}
mail_uid = $UID_NUM
mail_gid = $GID_NUM
first_valid_uid = $UID_NUM
last_valid_uid = $UID_NUM
default_internal_user = $USER_NAME
default_login_user = $USER_NAME

service imap-login {
  chroot =
  inet_listener imap {
    port = $PORT
  }
}
service dict {
  unix_listener dict {
    group = $USER_NAME
    mode = 0600
  }
}
service dict-async {
  unix_listener dict-async {
    group = $USER_NAME
    mode = 0600
  }
}
service anvil {
  unix_listener anvil {
    group = $USER_NAME
  }
  unix_listener anvil-auth-penalty {
    group = $USER_NAME
  }
}
service stats {
  unix_listener stats-writer {
    group = $USER_NAME
  }
}
service doveadm {
  extra_groups =
}
passdb passwd-file {
  default_password_scheme = plain
  passwd_file_path = /lab/users
}
userdb passwd-file {
  passwd_file_path = /lab/users
  fields {
    home = /lab/mail/%{user}
  }
}
import_environment {
  LD_LIBRARY_PATH=/usr/lib/dovecot:/usr/lib/x86_64-linux-gnu
}
EOF

# 5. Users and group. The dovecot group uses the caller's gid so the master can chgrp its
# runtime sockets without root.
printf 'test@example.test:{PLAIN}secret:%s:%s::/lab/mail/test@example.test::\n' \
  "$UID_NUM" "$GID_NUM" > "$LAB_DIR/users"
cp /etc/group "$LAB_DIR/group"
echo "dovecot:x:$GID_NUM:" >> "$LAB_DIR/group"

# 6. Seed one message if the maildir is empty.
MAILBOX="$LAB_DIR/mail/test@example.test"
mkdir -p "$MAILBOX"/{cur,new,tmp}
if [ -z "$(find "$MAILBOX/new" "$MAILBOX/cur" -type f -print -quit)" ]; then
  cp "$REPO_ROOT/tools/lab/fixtures/plain.eml" "$MAILBOX/new/1700000000.M1P1.lab"
fi

echo "Dovecot lab: 127.0.0.1:$PORT (test@example.test / secret)"
echo "Run: cargo test -p corvid-core-store --test lab_imap -- --ignored"

exec env PROOT_NO_SECCOMP=1 \
  LD_LIBRARY_PATH="$ROOT/usr/lib/x86_64-linux-gnu" \
  "$ROOT/usr/bin/proot" -r "$JAIL" -w / \
  -b /usr/lib/x86_64-linux-gnu:/usr/lib/x86_64-linux-gnu \
  -b /usr/lib64:/usr/lib64 \
  -b /etc:/etc \
  -b "$LAB_DIR/group:/etc/group" \
  -b /dev:/dev -b /proc:/proc \
  -b /usr/share/zoneinfo:/usr/share/zoneinfo \
  -b "$LAB_DIR:/lab" \
  /usr/bin/env LD_LIBRARY_PATH=/usr/lib/dovecot:/usr/lib/x86_64-linux-gnu \
  /usr/sbin/dovecot -F -c /lab/conf/dovecot.conf
