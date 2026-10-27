#!/bin/bash
set -euo pipefail
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 022

# Only explicit setup/removal invokes this script through the native macOS
# authorization dialog. The job itself always runs as its normal user.
mode=${1:-}
target_uid=${2:-}
if [[ $(id -u) -ne 0 || ! $target_uid =~ ^[1-9][0-9]*$ || ( $mode != prepare && $mode != remove ) || ( $mode == prepare && $# -ne 5 ) || ( $mode == remove && $# -ne 2 ) ]]; then
  echo 'Expected administrator-authorized prepare UID executable resources data, or remove UID.' >&2
  exit 2
fi
username=$(/usr/bin/id -nu "$target_uid")
if [[ ! $username =~ ^[a-zA-Z_][a-zA-Z0-9_.-]*$ || $(/usr/bin/id -u "$username") != "$target_uid" ]]; then
  echo 'The service requires a normal local user account.' >&2; exit 2
fi
label="io.llamadeck.runner.$target_uid"
job="system/$label"
plist="/Library/LaunchDaemons/$label.plist"
# The parent must survive reboot; /var/run is cleared before launchd registers
# socket-activated jobs and cannot contain an installer-created parent folder.
activation_directory="/private/var/db/llama-deck-$target_uid"
activation_socket="$activation_directory/activation.sock"
log_directory="/private/var/log/llama-deck-$target_uid"
marker="<!-- Llama Deck launchd service; UID=$target_uid; version=1 -->"

secure_directory() {
  local directory=$1 owner permissions
  [[ -d $directory && ! -L $directory ]] || { echo "Unsafe system directory: $directory" >&2; return 1; }
  owner=$(/usr/bin/stat -f %u "$directory")
  permissions=$(/usr/bin/stat -f %Lp "$directory")
  [[ $owner == 0 && $permissions =~ ^[0-7]{3,4}$ ]] && (( (8#$permissions & 022) == 0 )) || {
    echo "System integration directory is not protected: $directory" >&2; return 1;
  }
}
for directory in / /Library /Library/LaunchDaemons /private /private/var /private/var/db /private/var/log; do
  secure_directory "$directory"
done
if [[ -e $activation_directory || -L $activation_directory ]]; then
  secure_directory "$activation_directory"
elif [[ $mode == prepare ]]; then
  /usr/bin/install -d -o root -g wheel -m 0755 "$activation_directory"
fi
if [[ -e $log_directory || -L $log_directory ]]; then
  secure_directory "$log_directory"
elif [[ $mode == prepare ]]; then
  /usr/bin/install -d -o root -g wheel -m 0755 "$log_directory"
fi
secure_plist() {
  local owner permissions
  [[ -f $plist && ! -L $plist ]] || return 1
  owner=$(/usr/bin/stat -f %u "$plist")
  permissions=$(/usr/bin/stat -f %Lp "$plist")
  [[ $owner == 0 && $permissions =~ ^[0-7]{3,4}$ ]] && (( (8#$permissions & 022) == 0 )) || return 1
  /usr/bin/grep -Fqx -- "$marker" "$plist"
}
if [[ -e $plist || -L $plist ]]; then
  secure_plist || { echo 'An existing launchd file is not a protected Llama Deck service.' >&2; exit 2; }
fi
if [[ $mode == remove ]]; then
  for logfile in "$log_directory/launchd.log" "$log_directory/launchd-error.log"; do
    if [[ -e $logfile || -L $logfile ]]; then
      if [[ ! -f $logfile || -L $logfile || $(/usr/bin/stat -f %u "$logfile") != 0 ]]; then
        echo "An unexpected runner log prevents safe service removal: $logfile" >&2; exit 2
      fi
    fi
  done
fi
before_loaded=false
before_active=false
description=$(/bin/launchctl print "$job" 2>/dev/null) && before_loaded=true || true
if [[ $before_loaded == true ]]; then
  [[ -f $plist ]] || { echo 'A job with this name exists without its managed installation.' >&2; exit 2; }
  if /usr/bin/grep -Eq '^[[:space:]]*pid = [1-9][0-9]*$' <<< "$description"; then before_active=true; fi
fi
if [[ $mode == prepare && $before_active == true ]]; then
  echo 'Stop the runner in Llama Deck before repairing its service installation.' >&2; exit 2
fi
# A kernel file lock serializes authorization transactions and is released even
# after a crash/SIGKILL; a persistent directory lock would strand future setup.
lock="$activation_directory/install.lock"
if [[ ! -d $activation_directory ]]; then
  /usr/bin/install -d -o root -g wheel -m 0755 "$activation_directory"
fi
if [[ -e $lock || -L $lock ]]; then
  if [[ ! -f $lock || -L $lock || $(/usr/bin/stat -f %u "$lock") != 0 ]]; then
    echo 'The runner service installation lock is not a protected regular file.' >&2; exit 2
  fi
fi
exec 9>"$lock"
/bin/chmod 0600 "$lock"
if ! /usr/bin/lockf -s -t 0 9; then
  echo 'Another runner service operation is in progress. Wait for it to finish before retrying.' >&2; exit 2
fi
transaction=$(/usr/bin/mktemp -d "/Library/LaunchDaemons/.llama-deck-$target_uid.XXXXXX")
had_plist=false
mutated=false
if [[ -f $plist ]]; then
  had_plist=true
  /bin/cp -p "$plist" "$transaction/previous.plist"
fi
rollback() {
  local failed=false
  /bin/launchctl bootout "$job" >/dev/null 2>&1 || true
  if [[ $had_plist == true ]]; then
    /bin/cp -p "$transaction/previous.plist" "$plist" || failed=true
    if [[ $before_loaded == true ]]; then
      /bin/launchctl bootstrap system "$plist" || failed=true
    fi
  else
    /bin/rm -f "$plist" || failed=true
  fi
  [[ $failed == false ]]
}
finish() {
  local result=$?
  trap - EXIT HUP INT TERM
  set +e
  if [[ $result -ne 0 && $mutated == true ]]; then
    if ! rollback; then
      echo "Runner service rollback is incomplete; recovery files are retained in $transaction." >&2
      result=75
    fi
  fi
  if [[ $result != 75 ]]; then /bin/rm -rf "$transaction"; fi
  if [[ $result == 0 && $mode == remove ]]; then
    # These exact files belong to the fixed, root-protected integration. Do
    # not recursively remove either directory: unknown files are not ours.
    for logfile in "$log_directory/launchd.log" "$log_directory/launchd-error.log"; do
      if [[ -e $logfile || -L $logfile ]]; then
        if [[ -f $logfile && ! -L $logfile && $(/usr/bin/stat -f %u "$logfile") == 0 ]]; then
          /bin/rm -f "$logfile" || result=1
        else
          echo "An unexpected file was retained during service removal: $logfile" >&2
          result=1
        fi
      fi
    done
    /bin/rm -f "$lock" || result=1
    /bin/rmdir "$activation_directory" 2>/dev/null || true
    /bin/rmdir "$log_directory" 2>/dev/null || true
  fi
  exit "$result"
}
trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ $mode == remove ]]; then
  mutated=true
  if [[ $before_loaded == true ]]; then /bin/launchctl bootout "$job"; fi
  if /bin/launchctl print "$job" >/dev/null 2>&1; then
    echo 'launchd has not unloaded the runner service.' >&2; exit 1
  fi
  /bin/rm -f "$plist"
  # launchd normally unlinks its socket during bootout. A stale socket can be
  # removed here because this root-owned directory cannot be replaced by users.
  if [[ -S $activation_socket && ! -L $activation_socket ]]; then /bin/rm -f "$activation_socket"; fi
  echo 'The runner service was removed. App data and models were retained.'
  exit 0
fi

executable=$3
resources=$4
data_directory=$5
for value in "$executable" "$resources" "$data_directory"; do
  if [[ $value != /* || $value == *$'\n'* || $value == *$'\r'* ]]; then
    echo 'Service paths must be absolute paths without line breaks.' >&2; exit 2
  fi
  case "$value" in /private/tmp/*|/tmp/*|/private/var/folders/*|/Volumes/*)
    echo 'Move the app to Applications or build it in a persistent source folder before setup.' >&2; exit 2 ;;
  esac
done
if [[ ! -f $executable || ! -x $executable || ! -d $resources || ! -d $data_directory || -L $data_directory || $(/usr/bin/stat -f %u "$data_directory") != "$target_uid" ]]; then
  echo 'The app and resources must exist, and the data directory must belong to the service user.' >&2; exit 2
fi
home_directory=$(/usr/bin/dscl . -read "/Users/$username" NFSHomeDirectory | /usr/bin/sed 's/^NFSHomeDirectory: //')
if [[ $home_directory != /* || $home_directory == *$'\n'* || $home_directory == *$'\r'* ]]; then
  echo 'The local account does not have a supported home directory.' >&2; exit 2
fi
primary_gid=$(/usr/bin/id -g "$username")
for logfile in "$log_directory/launchd.log" "$log_directory/launchd-error.log"; do
  if [[ -e $logfile || -L $logfile ]]; then
    if [[ ! -f $logfile || -L $logfile || $(/usr/bin/stat -f %u "$logfile") != 0 ]]; then
      echo 'An existing runner log is not a protected regular file.' >&2; exit 2
    fi
  else
    /usr/bin/install -o root -g "$primary_gid" -m 0640 /dev/null "$logfile"
  fi
done
xml() {
  local value=$1
  value=${value//&/\&amp;}
  value=${value//</\&lt;}
  value=${value//>/\&gt;}
  value=${value//\"/\&quot;}
  value=${value//\'/\&apos;}
  printf '%s' "$value"
}
cat > "$transaction/prepared.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
$marker
<plist version="1.0"><dict>
  <key>Label</key><string>$label</string>
  <key>UserName</key><string>$(xml "$username")</string>
  <key>ProgramArguments</key><array>
    <string>$(xml "$executable")</string>
    <string>--headless</string>
    <string>--launchd-managed</string>
    <string>--resources</string><string>$(xml "$resources")</string>
    <string>--data-dir</string><string>$(xml "$data_directory")</string>
  </array>
  <key>EnvironmentVariables</key><dict>
    <key>HOME</key><string>$(xml "$home_directory")</string>
    <key>USER</key><string>$(xml "$username")</string>
    <key>PATH</key><string>/usr/bin:/bin:/usr/sbin:/sbin</string>
  </dict>
  <key>WorkingDirectory</key><string>$(xml "$data_directory")</string>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
  <key>ThrottleInterval</key><integer>1</integer>
  <key>ExitTimeOut</key><integer>30</integer>
  <key>Umask</key><integer>63</integer>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>$log_directory/launchd.log</string>
  <key>StandardErrorPath</key><string>$log_directory/launchd-error.log</string>
  <key>Sockets</key><dict><key>Activation</key><dict>
    <key>SockType</key><string>stream</string>
    <key>SockFamily</key><string>Unix</string>
    <key>SockPathName</key><string>$activation_socket</string>
    <key>SockPathOwner</key><integer>$target_uid</integer>
    <key>SockPathMode</key><integer>384</integer>
  </dict></dict>
</dict></plist>
EOF
/usr/bin/plutil -lint "$transaction/prepared.plist"
/usr/sbin/chown root:wheel "$transaction/prepared.plist"
/bin/chmod 0644 "$transaction/prepared.plist"
mutated=true
if [[ $before_loaded == true ]]; then /bin/launchctl bootout "$job"; fi
/bin/mv -f "$transaction/prepared.plist" "$plist"
/bin/launchctl bootstrap system "$plist"
/bin/launchctl print "$job" >/dev/null
if [[ ! -S $activation_socket || -L $activation_socket || $(/usr/bin/stat -f %u "$activation_socket") != "$target_uid" || $(/usr/bin/stat -f %Lp "$activation_socket") != 600 ]]; then
  echo 'launchd did not create the protected runner activation socket.' >&2; exit 1
fi
echo 'The runner service was installed. Inference starts only when requested.'
