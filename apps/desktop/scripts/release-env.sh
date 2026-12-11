# Sourced by build-macos-app.sh and release.sh. Expects SKIP_NOTARIZE (0 or 1).
# Exporte la clé de signature updater et les identifiants de notarisation Apple.

KEY_PATH="$HOME/.tauri/localvault_updater.key"
NOTARY_ENV="$HOME/.tauri/apple_notary.env"

# Clé de signature updater (minisign)
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  if [[ -f "$KEY_PATH" ]]; then
    TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_PATH")"
  else
    echo "ERREUR : clé de signature absente ($KEY_PATH) et TAURI_SIGNING_PRIVATE_KEY non défini." >&2
    exit 1
  fi
fi
export TAURI_SIGNING_PRIVATE_KEY
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"

# Identifiants de notarisation Apple (obligatoires par défaut)
if [[ "$SKIP_NOTARIZE" -eq 0 ]]; then
  if [[ -f "$NOTARY_ENV" ]]; then
    set -a
    # shellcheck source=/dev/null
    source "$NOTARY_ENV"
    set +a
  fi
  if [[ -n "${APPLE_API_KEY:-}" && -z "${APPLE_API_KEY_PATH:-}" ]]; then
    CANDIDATE_KEY="$HOME/.appstoreconnect/private_keys/AuthKey_${APPLE_API_KEY}.p8"
    if [[ -f "$CANDIDATE_KEY" ]]; then
      export APPLE_API_KEY_PATH="$CANDIDATE_KEY"
    fi
  fi
  if [[ ( -z "${APPLE_API_KEY_PATH:-}" || -z "${APPLE_API_KEY:-}" || -z "${APPLE_API_ISSUER:-}" ) && ( -z "${APPLE_ID:-}" || -z "${APPLE_PASSWORD:-}" || -z "${APPLE_TEAM_ID:-}" ) ]]; then
    echo "ERREUR : aucun identifiant de notarisation ($NOTARY_ENV absent et variables APPLE_API_* / APPLE_ID non définies)." >&2
    echo "Utilisez --skip-notarize uniquement pour un test interne." >&2
    exit 1
  fi
else
  unset APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
fi

# Soumet un fichier (.zip ou .dmg) à Apple et échoue s'il n'est pas accepté.
notarize() {
  local file="$1" output
  local credentials
  if [[ -n "${APPLE_API_KEY_PATH:-}" ]]; then
    credentials=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
  else
    credentials=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
  fi
  output="$(xcrun notarytool submit "$file" "${credentials[@]}" --wait 2>&1)" || { echo "$output" >&2; return 1; }
  echo "$output"
  if ! grep -q 'status: Accepted' <<<"$output"; then
    echo "ERREUR : Apple a refusé $file." >&2
    return 1
  fi
}
