AC_TARGET_OS=win AC_TARGET_CPU="${WIN_CPU:-x64}" source "$AC_MAC_BUILD_DIR/gn_defines.sh" || return
_win_drop=(target_os target_cpu enable_cdm_host_verification)
_win_add=(
  'target_os="win"'
  "target_cpu=\"${WIN_CPU:-x64}\""
  enable_cdm_host_verification=false
  enable_swiftshader=false
)
_win_args=()
for _arg in "${_gn_args[@]}"; do
  _name="${_arg%%=*}"
  _keep=1
  for _drop in "${_win_drop[@]}"; do
    [[ "$_name" == "$_drop" ]] && _keep=0
  done
  [[ $_keep == 1 ]] && _win_args+=("$_arg")
done
_gn_args=(${_win_args[@]+"${_win_args[@]}"} "${_win_add[@]}")
unset _win_args _win_drop _win_add _arg _name _keep _drop
export GN_DEFINES="${_gn_args[*]}"
