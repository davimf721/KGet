#!/bin/bash
#
# Check what run-device.sh says for each problem, with stand-ins for the tools
# of Apple and Rust: it needs no iPhone, no account and builds nothing.
#
# Usage: mobile/ios/test-run-device.sh

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/bin" "$T/root/mobile/ios" "$T/root/scripts"
cp "$HERE/run-device.sh" "$T/root/mobile/ios/"

fake() { cat >"$1"; chmod +x "$1"; }
fake "$T/root/scripts/gen-bindings.sh" <<<'#!/bin/bash'
fake "$T/bin/cargo" <<<'#!/bin/bash'
fake "$T/bin/rustup" <<'END'
#!/bin/bash
echo aarch64-apple-ios
END
fake "$T/bin/defaults" <<'END'
#!/bin/bash
python3 -c '
import os, plistlib, sys
team = lambda i, free: {"teamID": i, "isFreeProvisioningTeam": free}
prefs = {
    "none": {"DVTDeveloperAccountManagerAppleIDLists": {"IDE.Prod": []}},
    "no-team": {"DVTDeveloperAccountManagerAppleIDLists": {"IDE.Prod": [{}]}},
    "free": {"IDEProvisioningTeamByIdentifier": {"a": [team("FREE", True)]}},
    "other-shape": {"IDEProvisioningTeamByIdentifier": {"a": {"x": "FREE"}}},
    "both": {"IDEProvisioningTeamByIdentifier": {"a": [team("FREE", True), team("PAID", False)]}},
}[os.environ["ACCOUNT"]]
sys.stdout.buffer.write(plistlib.dumps(prefs))'
END
fake "$T/bin/xcodebuild" <<'END'
#!/bin/bash
[ "$1" = -version ] && exit 0
echo "$*" >>"$CALLS"
echo "$BUILD"
[ -z "$BUILD" ]
END
fake "$T/bin/xcrun" <<'END'
#!/bin/bash
case "$*" in
    "devicectl list devices"*)
        [ "$PHONES" = fails ] && exit 1
        python3 - "$PHONES" "${@: -1}" <<'PY'
import json, sys
devices = []
for n, phone in enumerate(sys.argv[1].split()):
    paired, mode, tunnel = phone.split(",")
    devices.append({
        "identifier": f"ID{n}",
        "hardwareProperties": {"platform": "iOS", "reality": "physical", "udid": f"UDID{n}"},
        "connectionProperties": {"pairingState": paired, "tunnelState": tunnel},
        "deviceProperties": {"developerModeStatus": mode, "name": f"Meu iPhone {n}"},
    })
json.dump({"result": {"devices": devices}}, open(sys.argv[2], "w"))
PY
        ;;
    "devicectl device install"*) echo "$*" >>"$CALLS"; echo "$INSTALL"; [ -z "$INSTALL" ] ;;
    "devicectl device process launch"*) echo "$*" >>"$CALLS"; echo "$LAUNCH"; [ -z "$LAUNCH" ] ;;
    *) echo "unexpected: xcrun $*" >&2; exit 1 ;;
esac
END

FAILED=0
export CALLS="$T/calls"
# check <name> <exit code> <text it says> [VAR=value...]
check() {
    local name="$1" want="$2" text="$3" got=0
    shift 3
    : >"$CALLS"
    env -u KGET_TEAM_ID -u KGET_BUNDLE_ID -u KGET_DEVICE PATH="$T/bin:$PATH" CARGO_TARGET_DIR="$T/target" \
        ACCOUNT=free PHONES=paired,enabled,disconnected BUILD= INSTALL= LAUNCH= "$@" \
        "$T/root/mobile/ios/run-device.sh" >"$T/out" 2>&1 || got=$?
    if [ "$got" = "$want" ] && grep -qF -- "$text" "$T/out" "$CALLS"; then
        echo "ok   $name"
    else
        echo "FAIL $name: exit $got, expected $want and \"$text\""
        sed 's/^/     /' "$T/out" "$CALLS"
        FAILED=1
    fi
}

check "all is well" 0 "Pronto: o KGetMini"
check "the free team signs" 0 "DEVELOPMENT_TEAM=FREE"
check "a paid team goes first" 0 "DEVELOPMENT_TEAM=PAID" ACCOUNT=both
check "the team can be given" 0 "DEVELOPMENT_TEAM=MINE" ACCOUNT=none KGET_TEAM_ID=MINE
check "another identifier" 0 "--device ID0 my.app" KGET_BUNDLE_ID=my.app
# After a good run, whose list must not be used again.
check "the list of iPhones fails" 1 "Ligue o iPhone neste Mac" PHONES=fails
check "no account" 1 "Coloque o seu Apple ID no Xcode" ACCOUNT=none
check "account without a team" 1 "não achei o time" ACCOUNT=no-team
check "no iPhone" 1 "Ligue o iPhone neste Mac" PHONES=
check "teams in another shape" 1 "KGET_TEAM_ID=" ACCOUNT=other-shape
check "both at once" 1 "  2. Ligue o iPhone" ACCOUNT=none PHONES=
check "iPhone not here now" 1 "Ligue o iPhone neste Mac" PHONES=paired,enabled,unavailable
check "Mac not trusted" 1 'toque em "Confiar"' PHONES=unpaired,unknown,unavailable
check "Developer Mode off" 1 "Ligue o Modo de Desenvolvedor" PHONES=paired,disabled,disconnected
check "two iPhones" 1 "ID1 Meu iPhone 1" PHONES="paired,enabled,connected paired,enabled,connected"
check "one that trusts the Mac" 0 "id=UDID1" PHONES="unpaired,unknown,unavailable paired,enabled,connected"
check "one of two" 0 "id=UDID1" PHONES="paired,enabled,connected paired,enabled,connected" KGET_DEVICE=ID1
check "session expired" 1 "entre de novo na conta" BUILD='error: No Account for Team "FREE".'
check "identifier taken" 1 "KGET_BUNDLE_ID=" \
    BUILD='error: The app identifier "x" cannot be registered to your development team because it is not available.'
check "old iOS" 1 "precisa do iOS 17" \
    BUILD="error: Meu iPhone's iOS 16.7 doesn't match KGetMini.app's iOS 17.0 deployment target."
check "locked while building" 1 "Desbloqueie e deixe a tela ligada" BUILD="error: Unlock Meu iPhone to continue"
check "other build error" 1 "O registro completo" BUILD="error: something else"
check "too many apps" 1 "permite 3 apps" \
    INSTALL="This device has reached the maximum number of installed apps using a free developer profile"
check "locked iPhone" 1 "Desbloqueie e deixe a tela ligada" INSTALL="The device is locked."
check "profile not trusted" 1 "VPN e Gerenciamento de Dispositivo" \
    LAUNCH="its profile has not been explicitly trusted by the user"
check "locked at the end" 1 "abra o app pelo ícone" \
    LAUNCH="because the device was not, or could not be, unlocked."
exit $FAILED
