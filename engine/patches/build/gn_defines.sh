_gn_args=(
  is_official_build=true
  chrome_pgo_phase=2
  is_debug=false
  dcheck_always_on=false
  symbol_level=0 blink_symbol_level=0 v8_symbol_level=0
  is_component_build=false
  forbid_non_component_debug_builds=false
  "target_cpu=\"$AC_TARGET_CPU\""
  "target_os=\"$AC_TARGET_OS\""
  proprietary_codecs=true
  'ffmpeg_branding="Chrome"'
  enable_mse_mpeg2ts_stream_parser=true
  enable_widevine=true
  'alternate_cdm_storage_id_key="968b476909da4373b08903c28e859454"'
  treat_warnings_as_errors=false
  fatal_linker_warnings=false
  clang_use_chrome_plugins=false
  enable_precompiled_headers=false
  safe_browsing_mode=0
  safe_browsing_use_unrar=false
  enable_reporting=false
  disable_fieldtrial_testing_config=true
  enable_hangout_services_extension=false
  enable_remoting=false
  exclude_unwind_tables=true
  'google_api_key=""'
  'google_default_client_id=""'
  'google_default_client_secret=""'
  use_official_google_api_keys=false
  use_unofficial_version_number=false
  v8_drumbrake_bounds_checks=true
  enable_iterator_debugging=false
  enable_updater=false
  enable_background_mode=false
  enable_downgrade_processing=false
  enable_resource_allowlist_generation=false
  optimize_webui=true
  enable_webui_generate_code_cache=false
  enable_pdf_save_to_drive=false
  'branding_file_path="//chrome/app/theme/ardia/BRANDING"'
)
if [[ "$AC_TARGET_OS" == linux ]]; then
  _gn_args+=(enable_cdm_host_verification=false enable_cdm_storage_id=false enable_rlz=false use_vaapi=true rtc_use_pipewire=true use_sysroot=true is_clang=true use_kerberos=false use_system_libffi=false ardia_shared_libwayland_client=true use_siso=true blink_enable_generated_code_formatting=false)
else
  _gn_args+=(enable_cdm_host_verification=true enable_cdm_storage_id=true enable_rlz=true)
fi
case "${AC_PGO_PHASE:-}" in
  "")
    [[ -z "${AC_PGO_DATA:-}" ]] || { echo "gn_defines.sh: AC_PGO_DATA goes with AC_PGO_PHASE=2" >&2; return 64; }
    _gn_pin=$(python3 -I "$AC_REPO/engine/patches/build/pgo.py" resolve "$AC_TARGET_OS-$AC_TARGET_CPU" "$CB/chromium_git/chromium/src" "$CHROMIUM_VERSION") || return 1
    if [[ -n "$_gn_pin" ]]; then _gn_args+=("pgo_data_path=\"$_gn_pin\""); fi
    unset _gn_pin
    ;;
  1 | 2)
    case "$(printf '%s' "${GN_OUT_CONFIGS:-}" | tr '[:upper:]' '[:lower:]')" in
      "" | release_gn_*)
        echo "gn_defines.sh: a PGO phase $AC_PGO_PHASE build needs an out dir of its own, never out/${GN_OUT_CONFIGS:-Release_GN_$AC_TARGET_CPU}" >&2
        return 64
        ;;
    esac
    if [[ "$AC_PGO_PHASE" == 1 && -n "${AC_PGO_DATA:-}" ]]; then
      echo "gn_defines.sh: AC_PGO_DATA goes with AC_PGO_PHASE=2, not an instrumented build" >&2
      return 64
    fi
    if [[ "$AC_PGO_PHASE" == 2 ]]; then
      _gn_pgo_problem=""
      if [[ "${AC_PGO_DATA:-}" != /* ]]; then
        _gn_pgo_problem="needs an absolute path, got '${AC_PGO_DATA:-}'"
      elif [[ "$AC_PGO_DATA" == *[\"\\\$\`]* || "$AC_PGO_DATA" == *$'\n'* ]]; then
        _gn_pgo_problem="can't hold a quote, backslash, dollar, backtick or newline: $AC_PGO_DATA"
      elif [[ ! -f "$AC_PGO_DATA" ]]; then
        _gn_pgo_problem="no such file: $AC_PGO_DATA"
      elif [[ ! -s "$AC_PGO_DATA" ]]; then
        _gn_pgo_problem="is empty: $AC_PGO_DATA"
      elif [[ "$(od -An -tx1 -N8 "$AC_PGO_DATA" | tr -d ' \n')" != ff6c70726f666981 ]]; then
        _gn_pgo_problem="isn't an indexed profile (llvm-profdata merge output; merge .profraw files first): $AC_PGO_DATA"
      fi
      if [[ -n "$_gn_pgo_problem" ]]; then
        echo "gn_defines.sh: AC_PGO_DATA $_gn_pgo_problem" >&2
        unset _gn_pgo_problem
        return 64
      fi
      unset _gn_pgo_problem
    fi
    _gn_pgo_args=()
    for _gn_pgo_arg in "${_gn_args[@]}"; do
      case "$_gn_pgo_arg" in
        chrome_pgo_phase=* | pgo_data_path=* | symbol_level=* | enable_resource_allowlist_generation=*) ;;
        *) _gn_pgo_args+=("$_gn_pgo_arg") ;;
      esac
    done
    _gn_args=(${_gn_pgo_args[@]+"${_gn_pgo_args[@]}"} "chrome_pgo_phase=$AC_PGO_PHASE" symbol_level=0 enable_resource_allowlist_generation=false)
    [[ "$AC_PGO_PHASE" == 2 ]] && _gn_args+=("pgo_data_path=\"$AC_PGO_DATA\"")
    unset _gn_pgo_args _gn_pgo_arg
    ;;
  *)
    echo "gn_defines.sh: AC_PGO_PHASE must be 1 (instrumented) or 2 (optimized), got '$AC_PGO_PHASE'" >&2
    return 64
    ;;
esac
export GN_DEFINES="${_gn_args[*]}"
