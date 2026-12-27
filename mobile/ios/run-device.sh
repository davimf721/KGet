#!/bin/bash
#
# Build KGetMini, install it on the iPhone connected by cable and open it.
# It speaks Portuguese and says what is missing on the Mac or on the iPhone.
#
# Usage: mobile/ios/run-device.sh [--build-only]
#   --build-only      build for iPhone without signing; needs no iPhone
#   CARGO_TARGET_DIR  Rust build directory (default: target)
#   KGET_TEAM_ID      Apple team, if the script does not find it in Xcode
#   KGET_BUNDLE_ID    another app identifier, if Apple refuses the default
#   KGET_DEVICE       identifier of the iPhone, if there are several
#
# The script never asks for the Apple ID or its password: Xcode does.

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$ROOT"

BUILD_ONLY=
case "${1:-}" in
    "") ;;
    --build-only) BUILD_ONLY=1 ;;
    -h|--help) sed -n '3,14p' "$0"; exit 0 ;;
    *) echo "Opção desconhecida: $1" >&2; exit 2 ;;
esac

TRIPLE=aarch64-apple-ios
APP_ID="${KGET_BUNDLE_ID:-io.github.davimf721.kget.mini}"
PROJECT="$HERE/KGetMini.xcodeproj"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
case "$TARGET_DIR" in /*) ;; *) TARGET_DIR="$ROOT/$TARGET_DIR" ;; esac
WORK="$TARGET_DIR/ios-device"
APP="$WORK/xcode/Build/Products/Release-iphoneos/KGetMini.app"
AGAIN="Depois rode de novo: mobile/ios/run-device.sh"
mkdir -p "$WORK"

stop() { printf '\n%s\n' "$1" >&2; exit 1; }

# The team of the Apple ID in Xcode; a free one (Personal Team) is enough.
# Prints nothing without an account, `?` for an account without a known team.
find_team() {
    defaults export com.apple.dt.Xcode - 2>/dev/null | python3 -c '
import plistlib, sys
try:
    prefs = plistlib.loads(sys.stdin.buffer.read())
except Exception:
    prefs = {}
try:
    teams = [t for ts in (prefs.get("IDEProvisioningTeamByIdentifier") or {}).values() for t in ts if t.get("teamID")]
    accounts = any((prefs.get("DVTDeveloperAccountManagerAppleIDLists") or {}).values())
    # A paid team first: its apps do not stop after 7 days.
    teams.sort(key=lambda t: bool(t.get("isFreeProvisioningTeam")))
    print(teams[0]["teamID"] if teams else "?" if accounts else "")
except Exception:
    # Xcode writes them in another way now.
    print("?")'
}

# "<identifier> <paired|...> <enabled|disabled|...> <name>" of each connected
# iPhone or iPad. Those that trust this Mac come alone, if there are any and
# KGET_DEVICE does not choose.
find_devices() {
    rm -f "$WORK/devices.json"
    xcrun devicectl list devices --json-output "$WORK/devices.json" >/dev/null 2>&1 || true
    python3 - "$WORK/devices.json" <<'PY'
import json, os, sys
try:
    devices = json.load(open(sys.argv[1]))["result"]["devices"]
except (OSError, ValueError, KeyError):
    devices = []
found = []
for d in devices:
    hard, link, soft = (d.get(k) or {} for k in ("hardwareProperties", "connectionProperties", "deviceProperties"))
    if hard.get("platform") not in ("iOS", "iPadOS") or hard.get("reality", "physical") != "physical":
        continue
    paired = link.get("pairingState", "unknown")
    # Known to this Mac, but not here now.
    if paired == "paired" and link.get("tunnelState") == "unavailable":
        continue
    found.append((d["identifier"], paired, soft.get("developerModeStatus", "unknown"), soft.get("name", "iPhone")))
if not os.environ.get("KGET_DEVICE"):
    found = [f for f in found if f[1] == "paired"] or found
for f in found:
    print(*f)
PY
}

TRUST_MAC='Desbloqueie o iPhone, toque em "Confiar" na pergunta sobre este computador e digite o código do iPhone.'
LOCKED='could not be,? unlocked|device (is|was) (pass(word|code).protected|locked)|reason: Locked|Unlock .* to continue'
DEV_MODE='Ligue o Modo de Desenvolvedor no iPhone: Ajustes > Privacidade e Segurança > Modo de Desenvolvedor (no fim da lista).
     O iPhone reinicia; depois, desbloqueie e confirme em "Ativar".
     Se a opção não aparecer: com o cabo ligado, abra o Xcode em Window > Devices and Simulators e olhe de novo.'

command -v cargo >/dev/null || stop "Falta o Rust neste Mac: instale em https://rustup.rs. $AGAIN"
xcodebuild -version >/dev/null 2>&1 ||
    stop "Falta o Xcode: instale pela App Store e abra uma vez. Se ele já está instalado, rode:
  sudo xcode-select -s /Applications/Xcode.app
$AGAIN"

if [ -z "$BUILD_ONLY" ]; then
    # Everything that only a person can do, before the long build.
    MISSING=()
    TEAM="${KGET_TEAM_ID:-$(find_team)}"
    case "$TEAM" in
        "") MISSING+=('Coloque o seu Apple ID no Xcode (o gratuito serve): menu Xcode > Settings > Accounts (ou Apple Accounts) > botão "+" > Apple ID.') ;;
        "?") MISSING+=("O Xcode tem uma conta, mas não achei o time dela. Abra o Xcode em Settings > Accounts, escolha a conta e veja se aparece um time (Personal Team).
     Se aparecer e este aviso continuar, rode com o código do time: KGET_TEAM_ID=XXXXXXXXXX mobile/ios/run-device.sh") ;;
    esac
    DEVICES="$(find_devices)"
    [ -z "${KGET_DEVICE:-}" ] || DEVICES="$(grep "^$KGET_DEVICE " <<<"$DEVICES" || true)"
    if [ -z "$DEVICES" ]; then
        MISSING+=("Ligue o iPhone neste Mac com o cabo. $TRUST_MAC
     Se ele já está ligado, tente outro cabo: alguns só carregam.")
    elif [ "$(wc -l <<<"$DEVICES")" -gt 1 ]; then
        MISSING+=("Há mais de um aparelho ligado. Deixe só um, ou rode com KGET_DEVICE=<código>:
$(awk '{ id = $1; sub(/^[^ ]+ [^ ]+ [^ ]+ /, ""); print "     " id " " $0 }' <<<"$DEVICES")")
    else
        read -r DEVICE PAIRED MODE NAME <<<"$DEVICES"
        if [ "$PAIRED" != paired ]; then
            MISSING+=("$TRUST_MAC")
        elif [ "$MODE" = disabled ]; then
            MISSING+=("$DEV_MODE")
        fi
    fi
    if [ ${#MISSING[@]} -gt 0 ]; then
        echo "Falta isto antes de instalar o KGetMini:" >&2
        n=1
        for item in "${MISSING[@]}"; do
            printf '\n  %d. %s\n' "$n" "$item" >&2
            n=$((n + 1))
        done
        stop "$AGAIN"
    fi
    echo "==> iPhone: $NAME"
fi

echo "==> Compilando o KGet (a primeira vez leva alguns minutos)"
rustup target list --installed | grep -qx "$TRIPLE" || rustup target add "$TRIPLE"
"$ROOT/scripts/gen-bindings.sh" swift
IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo build -p kget-ffi --lib --release --target "$TRIPLE"

echo "==> Montando o app"
SIGN=(CODE_SIGNING_ALLOWED=NO)
DESTINATION="generic/platform=iOS"
if [ -z "$BUILD_ONLY" ]; then
    echo '    Se o Mac pedir a senha para o "codesign" usar uma chave, é a senha deste Mac: digite e escolha "Sempre Permitir".'
    SIGN=(-allowProvisioningUpdates -allowProvisioningDeviceRegistration "DEVELOPMENT_TEAM=$TEAM")
    UDID="$(python3 -c '
import json, sys
for d in json.load(open(sys.argv[1]))["result"]["devices"]:
    if d["identifier"] == sys.argv[2]:
        print(d["hardwareProperties"]["udid"])' "$WORK/devices.json" "$DEVICE")"
    DESTINATION="id=$UDID"
fi
LOG="$WORK/xcodebuild.log"
rm -rf "$APP"
if ! xcodebuild -project "$PROJECT" -scheme KGetMini -configuration Release \
    -destination "$DESTINATION" -derivedDataPath "$WORK/xcode" \
    "KGET_ENGINE=$TARGET_DIR/$TRIPLE/release/libkget_ffi.a" \
    "PRODUCT_BUNDLE_IDENTIFIER=$APP_ID" "${SIGN[@]}" build >"$LOG" 2>&1; then
    grep -E 'error:' "$LOG" | sort -u | head -5 >&2 || true
    if grep -qiE 'No Accounts?( for Team|:)|Unable to log in|session has expired|Failed to authenticate' "$LOG"; then
        stop "O Xcode não conseguiu usar o seu Apple ID. Abra o Xcode em Settings > Accounts e entre de novo na conta. $AGAIN"
    elif grep -qiE 'license agreement|PLA Update' "$LOG"; then
        stop "A Apple pede que você aceite um contrato novo: entre em https://developer.apple.com/account. $AGAIN"
    elif grep -qiE 'cannot be registered to your development team|bundle identifier .*not available' "$LOG"; then
        stop "Outra conta já usa o identificador $APP_ID. Escolha um só seu, por exemplo:
  KGET_BUNDLE_ID=$APP_ID.meu mobile/ios/run-device.sh"
    elif grep -qiE 'maximum App ID limit' "$LOG"; then
        stop "A conta gratuita já criou o máximo de apps nos últimos 7 dias. Espere alguns dias, ou use o mesmo KGET_BUNDLE_ID de antes."
    elif grep -qiE 'Developer Mode (is )?disabled' "$LOG"; then
        stop "$DEV_MODE
$AGAIN"
    elif grep -qiE "$LOCKED" "$LOG"; then
        stop "O iPhone está bloqueado. Desbloqueie e deixe a tela ligada. $AGAIN"
    elif grep -qiE 'deployment target' "$LOG"; then
        stop "O iOS deste iPhone é antigo: o KGetMini precisa do iOS 17 ou mais novo. Atualize em Ajustes > Geral > Atualização de Software. $AGAIN"
    elif grep -qiE 'iOS [0-9.]+ is not installed|platform.*not installed' "$LOG"; then
        stop "Falta o suporte a iOS no Xcode (vários GB): xcodebuild -downloadPlatform iOS. $AGAIN"
    fi
    stop "O app não foi montado. O registro completo está em: $LOG"
fi
echo "    $APP"
[ -z "$BUILD_ONLY" ] || exit 0

echo "==> Instalando em $NAME"
LOG="$WORK/install.log"
if ! xcrun devicectl device install app --device "$DEVICE" "$APP" >"$LOG" 2>&1; then
    if grep -qiE "$LOCKED" "$LOG"; then
        stop "O iPhone está bloqueado. Desbloqueie e deixe a tela ligada. $AGAIN"
    elif grep -qiE 'Developer Mode' "$LOG"; then
        stop "$DEV_MODE
$AGAIN"
    elif grep -qiE 'maximum number of (installed )?apps' "$LOG"; then
        stop "A conta gratuita permite 3 apps instalados assim. Apague um deles do iPhone. $AGAIN"
    fi
    tail -8 "$LOG" >&2
    stop "O iPhone recusou a instalação. O registro completo está em: $LOG"
fi

echo "==> Abrindo o KGetMini"
LOG="$WORK/launch.log"
if ! xcrun devicectl device process launch --terminate-existing --device "$DEVICE" "$APP_ID" >"$LOG" 2>&1; then
    if grep -qiE 'explicitly trusted|invalid code signature|inadequate entitlements' "$LOG"; then
        stop 'O KGetMini está instalado, mas o iPhone ainda não confia no seu perfil. No iPhone, com internet:
  Ajustes > Geral > VPN e Gerenciamento de Dispositivo > toque no seu Apple ID > Confiar.
Depois abra o KGetMini pelo ícone. Não precisa rodar o script de novo.'
    elif grep -qiE "$LOCKED" "$LOG"; then
        stop "O KGetMini está instalado. O iPhone está bloqueado: desbloqueie e abra o app pelo ícone."
    fi
    tail -8 "$LOG" >&2
    stop "O KGetMini está instalado, mas não abriu daqui. Abra pelo ícone. O registro completo está em: $LOG"
fi
cat <<'END'

Pronto: o KGetMini está aberto no iPhone.
  1. O campo já traz um link de teste de 10 MB. Toque em Download, ou cole outro link público.
  2. O arquivo fica no app Arquivos > No Meu iPhone > KGetMini.
  3. Deixe o app na tela até terminar: em segundo plano o iOS para o download.
Com o Apple ID gratuito o app deixa de abrir depois de 7 dias. Para renovar, rode este script de novo.
END
