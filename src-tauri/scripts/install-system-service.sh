#!/bin/bash
set -euo pipefail
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH

# Only integration installation/removal needs administrator access. Runtime
# controls use scoped PolicyKit permission; the fixed helper handles boot only.
if [[ $# -lt 2 ]]; then
  echo 'Expected prepare UID executable resources data, or remove UID.' >&2; exit 2
fi
mode=$1
target_uid=$2
if [[ ( $mode != prepare && $mode != remove ) || ( $mode == prepare && $# -ne 5 ) || ( $mode == remove && $# -ne 2 && $# -ne 5 ) ]]; then
  echo 'Expected prepare UID executable resources data, or remove UID.' >&2; exit 2
fi
# The old five-argument removal call remains accepted, but these arguments are
# used only for preparation. Removal requires only the requesting account UID.
executable=${3:-}
resources=${4:-}
data_directory=${5:-}
if [[ $(id -u) -ne 0 || ! $target_uid =~ ^[1-9][0-9]*$ ]]; then
  echo 'A non-root user and an authenticated administrator are required.' >&2
  exit 2
fi
requesting_uid=${PKEXEC_UID:-${SUDO_UID:-}}
if [[ $requesting_uid != "$target_uid" ]]; then
  echo 'The service account must match the authenticated requesting user.' >&2
  exit 2
fi
# Removal operates on fixed root-owned integration files only. The original
# executable/resources may already have disappeared; do not inspect app data.
if [[ $mode == prepare ]]; then
  for value in "$executable" "$resources" "$data_directory"; do
    if [[ $value != /* || $value == *$'\n'* || $value == *$'\r'* ]]; then
      echo 'Service paths must be absolute paths without line breaks.' >&2; exit 2
    fi
  done
fi
passwd_entry=$(getent passwd "$target_uid")
IFS=: read -r username ignored passwd_uid primary_gid ignored home_directory ignored <<< "$passwd_entry"
if [[ $passwd_uid != "$target_uid" || ! $username =~ ^[a-zA-Z_][a-zA-Z0-9_.-]*\$?$ || $home_directory != /* || $home_directory == *$'\n'* || $home_directory == *$'\r'* ]]; then
  echo 'The requesting user does not have a supported local account.' >&2
  exit 2
fi
unit_name="llama-deck-${target_uid}.service"
unit_path="/etc/systemd/system/${unit_name}"
boot_path="/usr/local/libexec/llama-deck/boot-${target_uid}"
policy_path="/usr/share/polkit-1/actions/io.llamadeck.service.boot-${target_uid}.policy"
rule_path="/etc/polkit-1/rules.d/49-llama-deck-${target_uid}.rules"
managed_marker="# Llama Deck managed service; UID=$target_uid"
integration_marker="# Llama Deck service integration; UID=$target_uid; version=2"
lock_directory=/run/llama-deck

secure_directory() {
  local directory=$1 parent owner permissions
  if [[ -L $directory || ( -e $directory && ! -d $directory ) ]]; then
    echo "Unsafe service integration directory: $directory" >&2; return 1
  fi
  if [[ ! -d $directory ]]; then
    if [[ $mode == remove ]]; then return 0; fi
    parent=${directory%/*}
    [[ -n $parent ]] || parent=/
    secure_directory "$parent" || return 1
    install -d -o root -g root -m 0755 -- "$directory"
  fi
  owner=$(stat -c %u -- "$directory")
  permissions=$(stat -c %a -- "$directory")
  [[ $owner == 0 && $permissions =~ ^[0-7]{3,4}$ ]] && (( (8#$permissions & 022) == 0 )) || {
    echo "Service integration directory must be root-owned and not writable by other users: $directory" >&2; return 1;
  }
}
# Check ancestors too: a safe final directory inside a writable parent is not
# sufficient for an executable or policy later trusted by the system.
secure_tree() {
  local directory=$1 parent
  if [[ $directory != / ]]; then
    parent=${directory%/*}; [[ -n $parent ]] || parent=/
    secure_tree "$parent" || return 1
  fi
  secure_directory "$directory"
}
secure_tree "${unit_path%/*}"
secure_tree "${boot_path%/*}"
secure_tree "${policy_path%/*}"
secure_tree "${rule_path%/*}"
secure_tree "${lock_directory%/*}"
if [[ -L $lock_directory || ( -e $lock_directory && ! -d $lock_directory ) ]]; then
  echo 'The administrator service lock directory is invalid.' >&2; exit 2
fi
if [[ -e $lock_directory ]]; then secure_directory "$lock_directory"; fi
install -d -o root -g root -m 0700 -- "$lock_directory"
exec 9>"$lock_directory/install-${target_uid}.lock"
flock -n 9 || { echo 'Another Llama Deck service operation is in progress.' >&2; exit 2; }

secure_file() {
  local path=$1 marker=$2 owner permissions
  [[ -f $path && ! -L $path ]] || return 1
  owner=$(stat -c %u -- "$path")
  permissions=$(stat -c %a -- "$path")
  [[ $owner == 0 && $permissions =~ ^[0-7]{3,4}$ ]] && (( (8#$permissions & 022) == 0 )) || return 1
  # Match a whole marker line, including XML comment decoration for .policy.
  local line
  while IFS= read -r line; do
    [[ $line == "$marker" || $line == "<!-- $marker -->" ]] && return 0
  done < "$path"
  return 1
}
paths=("$unit_path" "$boot_path" "$policy_path" "$rule_path")
markers=("$managed_marker" "$integration_marker" "$integration_marker" "// $integration_marker")
for index in "${!paths[@]}"; do
  path=${paths[$index]}
  if [[ -e $path || -L $path ]]; then
    if ! secure_file "$path" "${markers[$index]}"; then
      echo "An existing integration file is not a regular root-owned Llama Deck file: $path" >&2; exit 2
    fi
  fi
done
systemctl_safe() {
  /usr/bin/timeout --signal=TERM --kill-after=5s 45s /usr/bin/systemctl "$@"
}
enabled_state() {
  local state= status=0
  state=$(systemctl_safe is-enabled "$unit_name" 2>/dev/null) || status=$?
  case "$status" in 0|1|3|4) printf '%s' "$state" ;; *) echo 'Unable to read service startup state.' >&2; return 1 ;; esac
}
active_state() {
  local status=0
  systemctl_safe is-active --quiet "$unit_name" || status=$?
  case "$status" in 0) printf true ;; 3|4) printf false ;; *) echo 'Unable to read service runtime state.' >&2; return 1 ;; esac
}
systemctl_safe show --property=Version --value >/dev/null
fragment=$(systemctl_safe show --property=FragmentPath --value "$unit_name")
if [[ -n $fragment && $fragment != "$unit_path" ]]; then
  echo 'A unit with this name is provided by another location.' >&2; exit 2
fi
before_enabled=$(enabled_state)
case "$before_enabled" in enabled|enabled-runtime|disabled|not-found|'') ;; *) echo "Unsupported service state: $before_enabled" >&2; exit 2 ;; esac
before_active=$(active_state)
if [[ ! -f $unit_path && ( $before_active == true || $before_enabled == enabled* ) ]]; then
  echo 'An active or enabled unit has no managed unit file.' >&2; exit 2
fi
if [[ $mode == prepare ]]; then
executable=$(realpath -e -- "$executable")
resources=$(realpath -e -- "$resources")
data_directory=$(realpath -e -- "$data_directory")
for value in "$executable" "$resources" "$data_directory"; do
  if [[ $value == *$'\n'* || $value == *$'\r'* ]]; then echo 'Resolved service paths must not contain line breaks.' >&2; exit 2; fi
  case "$value" in /tmp/*|/var/tmp/*|/run/*|*/.mount_*/*)
    echo 'Use a native installation or a persistent source checkout; temporary AppImage paths cannot run as a service.' >&2; exit 2 ;;
  esac
done
if [[ ! -f $executable || ! -x $executable || ! -d $resources || ! -d $data_directory || $(stat -c %u -- "$data_directory") != "$target_uid" ]]; then
  echo 'The app executable/resources must remain available and its data directory must belong to the requesting user.' >&2; exit 2
fi
fi
unit_word() {
  local escaped=$1
  escaped=${escaped//\\/\\\\}
  escaped=${escaped//\"/\\\"}
  escaped=${escaped//%/%%}
  if [[ ${2:-path} == exec ]]; then escaped=${escaped//\$/\$\$}; fi
  printf '"%s"' "$escaped"
}
transaction=$(mktemp -d /etc/systemd/system/.llama-deck-change.XXXXXX)
mutating=false
before_exists=()
changed=()
staged=()
for index in "${!paths[@]}"; do
  before_exists[$index]=false; changed[$index]=false
  if [[ -f ${paths[$index]} ]]; then
    before_exists[$index]=true
  fi
done
restore_enabled() {
  case "$before_enabled" in
    enabled) systemctl_safe enable "$unit_name" ;;
    enabled-runtime) systemctl_safe enable --runtime "$unit_name" ;;
    *) if [[ -f $unit_path ]]; then systemctl_safe disable "$unit_name"; fi ;;
  esac
}
rollback() {
  local failed=false index path temporary
  echo 'Service integration change failed; restoring the previous installation.' >&2
  for (( index=${#paths[@]}-1; index>=0; index-- )); do
    [[ ${changed[$index]} == true ]] || continue
    path=${paths[$index]}
    if [[ -e $path || -L $path ]]; then
      if ! secure_file "$path" "${markers[$index]}"; then
        echo "Integration file changed outside this operation: $path" >&2; failed=true; continue
      fi
    fi
    if [[ ${before_exists[$index]} == true ]]; then
      temporary="$path.llama-deck-restore-$$"
      staged+=("$temporary")
      cp -p -- "$transaction/previous.$index" "$temporary" && mv -f -- "$temporary" "$path" || failed=true
    else
      rm -f -- "$path" || failed=true
    fi
  done
  systemctl_safe daemon-reload || failed=true
  restore_enabled || failed=true
  if [[ $mode == remove && $before_active == true ]]; then
    # Only an uninstall rollback may start a service, and only if it was
    # running before this transaction. Installation itself never does so.
    local rollback_active=
    if rollback_active=$(active_state); then
      if [[ $rollback_active != true ]]; then systemctl_safe start "$unit_name" || failed=true; fi
    else failed=true
    fi
  fi
  local restored_enabled= restored_active=
  restored_enabled=$(enabled_state) || failed=true
  restored_active=$(active_state) || failed=true
  if [[ $before_enabled == not-found || -z $before_enabled ]]; then
    [[ $restored_enabled == not-found || -z $restored_enabled ]] || failed=true
  else [[ $restored_enabled == "$before_enabled" ]] || failed=true
  fi
  [[ $restored_active == "$before_active" ]] || failed=true
  for index in "${!paths[@]}"; do
    if [[ ${before_exists[$index]} == true ]]; then
      cmp -s -- "$transaction/previous.$index" "${paths[$index]}" || failed=true
    elif [[ -e ${paths[$index]} || -L ${paths[$index]} ]]; then failed=true
    fi
  done
  [[ $failed == false ]]
}
finish() {
  local status=$?
  trap - EXIT HUP INT TERM
  set +e
  if [[ $status -ne 0 && $mutating == true ]]; then
    if rollback; then status=1; else echo 'Rollback incomplete; refresh the service installation before another operation.' >&2; status=75; fi
  fi
  for path in "${staged[@]-}"; do if [[ -n $path ]]; then rm -f -- "$path"; fi; done
  if [[ $status == 75 ]]; then
    echo "Recovery files retained at $transaction" >&2
  else
    rm -rf -- "$transaction"
  fi
  if [[ $status == 0 && $mode == remove ]]; then
    # The open descriptor retains the transaction lock until this process
    # exits. Remove only this account's lock; other users' locks/helpers and
    # unknown files in the shared integration directories must be retained.
    rm -f -- "$lock_directory/install-${target_uid}.lock" || status=1
    rmdir -- "$lock_directory" 2>/dev/null || true
    rmdir -- "${boot_path%/*}" 2>/dev/null || true
  fi
  exit "$status"
}
trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
for index in "${!paths[@]}"; do
  if [[ ${before_exists[$index]} == true ]]; then cp -p -- "${paths[$index]}" "$transaction/previous.$index"; fi
done
if [[ $mode == remove ]]; then
  any_installed=false
  for index in "${!paths[@]}"; do
    if [[ ${before_exists[$index]} == true ]]; then any_installed=true; fi
  done
  if [[ $any_installed == false ]]; then exit 0; fi
  mutating=true
  if [[ ${before_exists[0]} == true ]]; then
    # Stop even an inactive unit to cancel any queued activation before removing
    # its unit. These commands are fixed to this user's managed runner only.
    systemctl_safe stop "$unit_name"
    [[ $(active_state) == false ]] || { echo 'The runner is still active; its installation was retained.' >&2; exit 1; }
    systemctl_safe disable --runtime "$unit_name"
    systemctl_safe disable "$unit_name"
    [[ $(enabled_state) == disabled ]] || { echo 'The runner is still enabled; its installation was retained.' >&2; exit 1; }
  fi
  # Revoke the permission first, then remove the fixed helper and unit. User
  # settings, models, downloads, source files and build dependencies are never
  # included in this transaction.
  for (( index=${#paths[@]}-1; index>=0; index-- )); do
    if [[ ${before_exists[$index]} == true ]]; then
      changed[$index]=true
      rm -f -- "${paths[$index]}"
    fi
  done
  systemctl_safe daemon-reload
  [[ $(active_state) == false ]] || { echo 'The runner remains active after removal.' >&2; exit 1; }
  after_enabled=$(enabled_state)
  [[ $after_enabled == not-found || -z $after_enabled ]] || { echo 'The runner remains registered after removal.' >&2; exit 1; }
  for path in "${paths[@]}"; do
    [[ ! -e $path && ! -L $path ]] || { echo 'A runner integration file remains after removal.' >&2; exit 1; }
  done
  exit 0
fi
cat > "$transaction/new.0" <<UNIT
$managed_marker
$integration_marker
[Unit]
Description=Llama Deck model runner for $username
After=network-online.target
Wants=network-online.target
RequiresMountsFor=$(unit_word "$executable") $(unit_word "$resources") $(unit_word "$data_directory")

[Service]
Type=simple
User=$target_uid
Environment=$(unit_word "HOME=$home_directory")
ExecStart=$(unit_word "$executable" exec) --headless --data-dir $(unit_word "$data_directory" exec) --resources $(unit_word "$resources" exec)
Restart=on-failure
RestartSec=3
TimeoutStartSec=30
TimeoutStopSec=15
KillMode=control-group
UMask=0077
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full

[Install]
WantedBy=multi-user.target
UNIT
cat > "$transaction/new.1" <<'BOOT'
#!/bin/bash
# Llama Deck service integration; UID=@UID@; version=2
set -euo pipefail
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
if [[ $# -ne 1 || ( $1 != enable && $1 != disable ) || $(id -u) != 0 || ${PKEXEC_UID:-} != @UID@ ]]; then
  echo 'Only this Llama Deck account may change its runner startup.' >&2; exit 2
fi
unit_name=llama-deck-@UID@.service
unit_path=/etc/systemd/system/llama-deck-@UID@.service
helper_path=/usr/local/libexec/llama-deck/boot-@UID@
lock_directory=/run/llama-deck
secure() {
  local path=$1 owner permissions
  [[ ! -L $path ]] || return 1
  owner=$(stat -c %u -- "$path")
  permissions=$(stat -c %a -- "$path")
  [[ $owner == 0 && $permissions =~ ^[0-7]{3,4}$ ]] && (( (8#$permissions & 022) == 0 ))
}
secure_tree() {
  local directory=$1 parent
  [[ -d $directory ]] && secure "$directory" || return 1
  if [[ $directory != / ]]; then
    parent=${directory%/*}; [[ -n $parent ]] || parent=/
    secure_tree "$parent" || return 1
  fi
}
secure_tree "${unit_path%/*}" && secure_tree "${helper_path%/*}" && secure_tree "${lock_directory%/*}" &&
  [[ -f $helper_path && -x $helper_path ]] && secure "$helper_path" && [[ -f $unit_path ]] && secure "$unit_path" || {
  echo 'The Llama Deck service installation must be repaired.' >&2; exit 2;
}
# /run is cleared at boot. Recreate only this fixed private lock directory.
if [[ ! -e $lock_directory && ! -L $lock_directory ]]; then
  install -d -o root -g root -m 0700 -- "$lock_directory"
fi
secure_tree "$lock_directory" || { echo 'Unsafe runner lock directory.' >&2; exit 2; }
IFS= read -r marker < "$unit_path" || true
[[ $marker == '# Llama Deck managed service; UID=@UID@' ]] || { echo 'Unexpected runner unit.' >&2; exit 2; }
exec 9>"$lock_directory/install-@UID@.lock"
flock -n 9 || { echo 'Another Llama Deck service operation is in progress.' >&2; exit 2; }
systemctl_safe() { /usr/bin/timeout --signal=TERM --kill-after=5s 45s /usr/bin/systemctl "$@"; }
enabled_state() {
  local state= status=0
  state=$(systemctl_safe is-enabled "$unit_name" 2>/dev/null) || status=$?
  case "$status" in 0|1|3|4) printf '%s' "$state" ;; *) return 1 ;; esac
}
active_state() {
  local status=0
  systemctl_safe is-active --quiet "$unit_name" || status=$?
  case "$status" in 0) printf true ;; 3|4) printf false ;; *) return 1 ;; esac
}
fragment=$(systemctl_safe show --property=FragmentPath --value "$unit_name")
[[ $fragment == "$unit_path" ]] || { echo 'Unexpected runner unit location.' >&2; exit 2; }
before_enabled=$(enabled_state)
case "$before_enabled" in enabled|enabled-runtime|disabled) ;; *) echo 'Unsupported runner startup state.' >&2; exit 2 ;; esac
before_active=$(active_state)
mutating=false
finish() {
  local status=$? restored_enabled= restored_active= failed=false
  trap - EXIT HUP INT TERM
  set +e
  if [[ $status -ne 0 && $mutating == true ]]; then
    case "$before_enabled" in
      enabled) systemctl_safe enable "$unit_name" || failed=true ;;
      enabled-runtime) systemctl_safe enable --runtime "$unit_name" || failed=true ;;
      disabled) systemctl_safe disable "$unit_name" || failed=true ;;
    esac
    restored_enabled=$(enabled_state) || failed=true
    restored_active=$(active_state) || failed=true
    [[ $restored_enabled == "$before_enabled" && $restored_active == "$before_active" ]] || failed=true
    if [[ $failed == true ]]; then echo 'Startup rollback incomplete; refresh the runner state.' >&2; status=75; else status=1; fi
  fi
  exit "$status"
}
trap finish EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
if [[ ( $1 == enable && $before_enabled == enabled ) || ( $1 == disable && $before_enabled == disabled ) ]]; then exit 0; fi
mutating=true
if [[ $1 == disable && $before_enabled == enabled-runtime ]]; then systemctl_safe disable --runtime "$unit_name"; fi
systemctl_safe "$1" "$unit_name"
after_enabled=$(enabled_state)
if [[ $1 == enable ]]; then [[ $after_enabled == enabled ]]; else [[ $after_enabled == disabled ]]; fi
[[ $(active_state) == "$before_active" ]] || { echo 'Startup configuration unexpectedly changed runner activity.' >&2; exit 1; }
BOOT
boot_contents=$(< "$transaction/new.1")
printf '%s\n' "${boot_contents//@UID@/$target_uid}" > "$transaction/new.1"
cat > "$transaction/new.2" <<POLICY
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN" "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig>
<!-- $integration_marker -->
  <action id="io.llamadeck.service.boot-$target_uid">
    <description>Change Llama Deck runner startup</description>
    <message>Change startup for your Llama Deck runner</message>
    <defaults><allow_any>no</allow_any><allow_inactive>no</allow_inactive><allow_active>no</allow_active></defaults>
    <annotate key="org.freedesktop.policykit.exec.path">$boot_path</annotate>
  </action>
</policyconfig>
POLICY
cat > "$transaction/new.3" <<RULE
$integration_marker
polkit.addRule(function(action, subject) {
    if (subject.user !== "$username") return;
    if (action.id === "org.freedesktop.systemd1.manage-units" &&
        action.lookup("unit") === "$unit_name" &&
        (action.lookup("verb") === "start" || action.lookup("verb") === "stop")) {
        return polkit.Result.YES;
    }
    if (action.id === "io.llamadeck.service.boot-$target_uid" &&
        action.lookup("program") === "$boot_path") {
        return polkit.Result.YES;
    }
});
RULE
# Rules use a JavaScript comment, not the shell marker syntax.
rule_contents=$(< "$transaction/new.3")
printf '// %s\n%s\n' "$integration_marker" "${rule_contents#*$'\n'}" > "$transaction/new.3"
# secure_file accepts the JS marker used by the policy rule too.
markers[3]="// $integration_marker"
permissions=(0644 0755 0644 0644)
for index in "${!paths[@]}"; do
  path=${paths[$index]}
  if [[ ${before_exists[$index]} == true && $(stat -c %a -- "$path") == "${permissions[$index]#0}" ]] && cmp -s -- "$transaction/new.$index" "$path"; then continue; fi
  temporary="$path.llama-deck-stage-$$"
  [[ ! -e $temporary && ! -L $temporary ]] || { echo 'A service installation staging file already exists.' >&2; exit 2; }
  staged+=("$temporary")
  install -o root -g root -m "${permissions[$index]}" -- "$transaction/new.$index" "$temporary"
  mutating=true
  changed[$index]=true
  mv -f -- "$temporary" "$path"
done
if [[ ${changed[0]} == true ]]; then systemctl_safe daemon-reload; fi
after_enabled=$(enabled_state)
expected_enabled=$before_enabled
if [[ ${before_exists[0]} == false ]]; then expected_enabled=disabled; fi
[[ $after_enabled == "$expected_enabled" ]] || { echo 'Installing the service unexpectedly changed its boot startup.' >&2; exit 1; }
[[ $(active_state) == "$before_active" ]] || { echo 'Installing the service unexpectedly changed runner activity.' >&2; exit 1; }
