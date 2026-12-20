source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
if [[ "${AC_PGO_PHASE:-}" == 1 ]]; then
  export GN_OUT_CONFIGS=PGO_Instrument
fi
