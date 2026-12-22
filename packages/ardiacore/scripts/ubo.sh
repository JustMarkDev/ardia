#!/usr/bin/env bash
set -euo pipefail

vendor="$(cd "$(dirname "$0")/.." && pwd)/vendor"

UBO_REPO="imputnet/uBlock"
UBO_VERSION="1.77.4-5"
UBO_ASSET_ID="850907705"
UBO_SHA256="68c7014112b227071e2c754e3fe840d6f6c224b487584227abd6e2a4aba749da"
UBO_KEY="MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAyqQYDhKkM6NlQjOgb11DpHQHsqvK4IMPDIDhvmR47JDGOrf/UyI6+wmx9MfMuqzUBFigip+57UUr+mWoWtI4eNga1zKb8wEphTDmm0Oo0NHInSlN5t8FmUEPjJ0WVf+CiwA3ucf32OAe+1akOLtMAgHqe4jax7k/b69miKDz3gvi7lEPmP+H4XDoQ3dOSgEHyjyP4Nf7QgPPrvK2zkB+8q17T0w2bTApETDDkr45K563pxBqb7i9JmYPP+sXQEB8qDevA5BlPAYBAINFZPOO+SOPpMUguOSA/eb1mjNcfLMGwJs1Zn5ejxqT3RgceqjrN86AgpQvCVeqFtcal/LZFwIDAQAB"
UBO_PATCH="51"
ubo="$vendor/ubo"
stamp="$UBO_VERSION-$UBO_PATCH"
installed() { [ -f "$ubo/.version" ] && [ "$(cat "$ubo/.version")" = "$stamp" ]; }
if ! installed && [ -z "${UBO_LOCKED:-}" ]; then
  mkdir -p "$ubo"
  UBO_LOCKED=1 exec lockf -k -t 600 "$ubo/.lock" "$0"
fi
if ! installed; then
  mkdir -p "$ubo"
  zip="$ubo/uBlock0_$UBO_VERSION.chromium.zip"
  archive="$zip"
  if [ ! -f "$zip" ]; then
    url="https://github.com/$UBO_REPO/releases/download/$UBO_VERSION/uBlock0_$UBO_VERSION.chromium.zip"
    echo "Downloading $url"
    archive="$zip.part"
    trap 'rm -f "$zip.part"' EXIT
    download=(curl -fL --connect-timeout 15 --max-time 300 --speed-limit 1024 --speed-time 30 --retry 3 -o "$archive")
    if ! status="$("${download[@]}" -w '%{http_code}' "$url")"; then
      [ "$status" = 403 ] || exit 1
      "${download[@]}" -H 'Accept: application/octet-stream' "https://api.github.com/repos/$UBO_REPO/releases/assets/$UBO_ASSET_ID"
    fi
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$UBO_SHA256  $archive" | sha256sum -c -
  else
    echo "$UBO_SHA256  $archive" | shasum -a 256 -c -
  fi
  if [ "$archive" != "$zip" ]; then
    mv "$archive" "$zip"
    trap - EXIT
  fi
  rm -rf "$ubo/unzip" "$ubo/ext.new" "$ubo/ext.old"
  py="$(command -v python3 || command -v python)"
  if command -v unzip >/dev/null 2>&1; then
    unzip -q "$zip" -d "$ubo/unzip"
  else
    "$py" -I -m zipfile -e "$zip" "$ubo/unzip"
  fi
  mv "$ubo/unzip/uBlock0.chromium" "$ubo/ext.new"
  rm -rf "$ubo/unzip"
  "$py" -I - "$ubo/ext.new" "$UBO_KEY" "$UBO_PATCH" <<'PY'
import json, os, sys
ext, key, level = sys.argv[1], sys.argv[2], sys.argv[3]
path = os.path.join(ext, "manifest.json")
with open(path, encoding="utf-8") as handle:
    manifest = json.load(handle)
manifest["key"] = key
manifest["version_name"] = manifest["version"]
manifest["version"] = f"{manifest['version']}.{level}"
manifest["incognito"] = "spanning"
web = ["http://*/*", "https://*/*", "ws://*/*", "wss://*/*"]
if manifest["permissions"].count("<all_urls>") != 1:
    sys.exit("ubo.sh: manifest.json no longer asks for <all_urls>")
manifest["permissions"] = [p for p in manifest["permissions"] if p != "<all_urls>"] + web
scripts = manifest["content_scripts"]
kept = [entry for entry in scripts if entry["js"] not in (["/js/scriptlets/subscriber.js"], ["/js/scriptlets/updater.js"])]
if len(kept) != len(scripts) - 2:
    sys.exit("ubo.sh: manifest.json no longer has the subscriber and updater content scripts")
manifest["content_scripts"] = kept
storage = manifest.get("storage")
if not isinstance(storage, dict) or "managed_schema" not in storage:
    sys.exit("ubo.sh: manifest.json no longer declares storage.managed_schema")
del storage["managed_schema"]
if not storage:
    del manifest["storage"]
with open(path, "w", encoding="utf-8", newline="\n") as handle:
    json.dump(manifest, handle, indent=2)
assets_path = os.path.join(ext, "assets/assets.json")
with open(assets_path, encoding="utf-8") as handle:
    assets_registry = json.load(handle)
for key, entry in assets_registry.items():
    if not isinstance(entry, dict):
        continue
    if "^cdnURLs" in entry:
        cdn_urls = entry.pop("^cdnURLs")
        entry["cdnURLs"] = cdn_urls
        urls = entry.get("contentURL", [])
        if isinstance(urls, str):
            urls = [urls]
        if cdn_urls and not any(isinstance(u, str) and u.startswith(("http://", "https://")) for u in urls):
            entry["contentURL"] = [cdn_urls[0], *urls]
    if "^patchURLs" in entry:
        entry["patchURLs"] = entry.pop("^patchURLs")
    if entry.get("parent") == "Helium filters":
        entry["parent"] = "Built-in filters"
    if isinstance(entry.get("title"), str) and entry["title"].startswith("Helium filters"):
        entry["title"] = entry["title"].replace("Helium filters", "Built-in filters", 1)
for key, remote in (
    ("adguard-generic", ["https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt"]),
    ("adguard-cookies", ["https://filters.adtidy.org/extension/ublock/filters/18.txt"]),
):
    if key in assets_registry and not assets_registry[key].get("contentURL"):
        assets_registry[key]["contentURL"] = remote
for key, remote in (
    ("plowe-0", "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=hosts&showintro=1&mimetype=plaintext"),
    ("public_suffix_list.dat", "https://publicsuffix.org/list/public_suffix_list.dat"),
):
    if key in assets_registry:
        urls = assets_registry[key].get("contentURL", [])
        if isinstance(urls, str):
            urls = [urls]
        if remote not in urls:
            assets_registry[key]["contentURL"] = [remote, *urls]
for key in (
    "adguard-generic",
    "adguard-cookies",
    "adguard-spyware-url",
    "easylist-newsletters",
    "easylist-notifications",
    "fanboy-cookiemonster",
    "ublock-annoyances",
    "ublock-cookies-easylist",
):
    if key in assets_registry:
        assets_registry[key]["off"] = True
with open(assets_path, "w", encoding="utf-8", newline="\n") as handle:
    json.dump(assets_registry, handle, indent=2, ensure_ascii=False)
    handle.write("\n")
def patch(rel, old, new):
    path = os.path.join(ext, rel)
    with open(path, encoding="utf-8") as handle:
        source = handle.read()
    if source.count(old) != 1:
        sys.exit(f"ubo.sh: {rel} no longer has exactly one {old.strip().splitlines()[0]!r}")
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(source.replace(old, new))
patch("js/cachestorage.js",
      "        select(api) {",
      """        async seedFilteringEngines(storage) {
            const engines = {};
            const keys = [ 'Main', 'ExtFilteringEngine', 'NetFilteringEngine' ]
                .map(name => 'cache/selfie/staticArdia2' + name);
            const [ saved, ...decoded ] = await Promise.allSettled([
                extensionStorage.set(storage),
                ...keys.map(key => {
                    engines[key] = storage[key];
                    return decompress(engines, key);
                }),
            ]);
            if ( saved.status === 'rejected' ) { throw saved.reason; }
            if ( decoded.some(result => result.status === 'rejected') ) { return; }
            if ( keys.every(key => engines[key] instanceof Object) ) {
                await idbStorage.set(engines);
            }
        },

        select(api) {""")
patch("js/cachestorage.js",
      """            const results = await Promise.all([
                cacheAPIs[fastCache].keys(regex),
                extensionStorage.get(null).catch(( ) => {}),
            ]);
            const keys = new Set(results[0]);
            const bin = results[1] || {};
            for ( const key of Object.keys(bin) ) {""",
      """            const localKeys = () => extensionStorage.get(null).then(Object.keys);
            const local = globalThis.chrome?.storage?.local;
            const results = await Promise.all([
                cacheAPIs[fastCache].keys(regex),
                (typeof local?.getKeys === 'function'
                    ? local.getKeys().catch(localKeys)
                    : localKeys()).catch(() => []),
            ]);
            const keys = new Set(results[0]);
            for ( const key of results[1] ) {""")
patch("js/cachestorage.js",
      """            const req = table.openCursor();
            req.onsuccess = ev => {
                const cursor = ev.target && ev.target.result;
                if ( !cursor ) { return; }
                if ( regex && regex.test(cursor.key) === false ) { return; }
                keys.push(cursor.key);
                cursor.continue();""",
      """            const req = table.openKeyCursor();
            req.onsuccess = ev => {
                const cursor = ev.target && ev.target.result;
                if ( !cursor ) { return; }
                if ( !regex || regex.test(cursor.key) ) { keys.push(cursor.key); }
                cursor.continue();""")
patch("js/static-net-filtering.js",
      """    const newLen = roundToFilterDataPageSize(len);""",
      """    const extra = Math.min(filterData.length >>> 1, FILTER_DATA_PAGE_SIZE * 16);
    const capacity = len + extra < 0x7fff0000 ? Math.max(len, filterData.length + extra) : len;
    const newLen = roundToFilterDataPageSize(capacity);""")
patch("js/about.js",
      "    dom.text('#aboutNameVer', `${appData.name} ${appData.version} (Helium)`);\n",
      "    dom.text('#aboutNameVer', appData.name + ' ' + appData.version);\n")
patch("js/background.js", "prefetchingDisabled: true,", "prefetchingDisabled: false,")
patch("js/background.js", "    noDashboard: false,", "    noDashboard: true,")
patch("js/background.js", "    autoUpdateDelayAfterLaunch: 37,", "    autoUpdateDelayAfterLaunch: 600,")
patch("js/background.js", "    selfieDelayInSeconds: 53,", "    selfieDelayInSeconds: 3,")
patch("js/background.js", "    showIconBadge: true,", "    showIconBadge: false,")
patch("js/background.js", "    contextMenuEnabled: true,", "    contextMenuEnabled: false,")
patch("js/contextmenu.js", "    newBits |= SUBSCRIBE_TO_LIST_BIT;\n", "")
patch("js/contextmenu.js",
      "const VIEW_SOURCE_BIT            = 0b10000;\n",
      "const VIEW_SOURCE_BIT            = 0b10000;\n"
      "const ARDIA_HIDE_ELEMENT_BIT     = 0b100000;\n")
patch("js/contextmenu.js",
      "const onEntryClicked = function(details, tab) {\n",
      "chrome.webNavigation.onBeforeNavigate.addListener(({ tabId, frameId }) => {\n"
      "    if ( frameId === 0 && µb.ardiaHideElementFrameClick?.tabId === tabId ) {\n"
      "        µb.ardiaHideElementFrameClick = null;\n"
      "    }\n"
      "});\n"
      "\n"
      "const onEntryClicked = function(details, tab) {\n"
      "    if ( details.menuItemId === 'ardia-hideElement' ) {\n"
      "        if ( tab === undefined || /^https?:\\/\\//.test(tab.url) === false ) { return; }\n"
      "        µb.ardiaHideElementFrameClick = { tabId: tab.id, pageUrl: tab.url, frameId: details.frameId, at: Date.now() };\n"
      "        return;\n"
      "    }\n")
patch("js/contextmenu.js",
      "const menuEntries = {\n",
      "const menuEntries = {\n"
      "    ardiaHideElement: {\n"
      "        id: 'ardia-hideElement',\n"
      "        title: 'Hide Element\u2026',\n"
      "        contexts: [ 'all' ],\n"
      "        documentUrlPatterns: [ 'http://*/*', 'https://*/*' ],\n"
      "    },\n")
patch("js/contextmenu.js",
      "    if ( newBits === currentBits ) { return; }\n"
      "    currentBits = newBits;\n"
      "    const usedEntries = [];\n",
      "    newBits |= ARDIA_HIDE_ELEMENT_BIT;\n"
      "    if ( newBits === currentBits ) { return; }\n"
      "    currentBits = newBits;\n"
      "    const usedEntries = [ menuEntries.ardiaHideElement ];\n")
patch("js/vapi-background.js",
      "        let version = manifest.version_name || manifest.version;\n",
      "        let version = manifest.version;\n")
patch("js/start.js",
      "    redirectEngine.invalidateResourcesSelfie(io);\n};\n",
      "    redirectEngine.invalidateResourcesSelfie(io);\n"
      "    µb.compiledFormatChanged = true;\n"
      "    µb.selfieManager.destroy();\n"
      "};\n")
patch("js/vapi-background.js",
      "    if ( webext.storage.managed instanceof Object === false ) {\n        return {",
      "    if ( true ) {\n        return {")
patch("js/start.js",
      "        if ( lastVersionInt === 0 && vAPI.webextFlavor.soup.has('chromium') ) {\n"
      "            vAPI.app.restart();\n"
      "            return;\n"
      "        }\n",
      "")
patch("js/start.js",
      "        let needEmergencyUpdate = false;\n"
      "        const entries = await io.getUpdateAges({\n"
      "            filters: µb.selectedFilterLists,\n"
      "            internal: [ '*' ],\n"
      "        });\n"
      "        for ( const entry of entries ) {\n"
      "            if ( entry.ageNormalized < 2 ) { continue; }\n"
      "            needEmergencyUpdate = true;\n"
      "            break;\n"
      "        }\n"
      "        const updateDelay = needEmergencyUpdate\n"
      "            ? 2000\n"
      "            : µb.hiddenSettings.autoUpdateDelayAfterLaunch * 1000;\n"
      "        µb.scheduleAssetUpdater({\n"
      "            auto: true,\n"
      "            updateDelay,\n"
      "            fetchDelay: needEmergencyUpdate ? 1000 : undefined\n"
      "        });\n",
      "        µb.scheduleAssetUpdater({\n"
      "            auto: true,\n"
      "            updateDelay: µb.hiddenSettings.autoUpdateDelayAfterLaunch * 1000,\n"
      "        });\n")
patch("js/start.js",
      "            µb.scheduleAssetUpdater({ auto: true, updateDelay: 2000, fetchDelay : 1000 });\n",
      "            µb.scheduleAssetUpdater({ auto: true, updateDelay: µb.hiddenSettings.autoUpdateDelayAfterLaunch * 1000 });\n")
patch("js/storage.js",
      "        this.badLists.size === 0 ? io.get('ublock-badlists') : false,\n",
      "        this.badLists.size === 0 ? io.get('ublock-badlists', { favorLocal: true }) : false,\n")
patch("js/storage.js",
      "    let loadingPromise;\n"
      "    let t0 = 0;\n",
      "    let loadingPromise;\n"
      "    let t0 = 0;\n"
      "    let suspended = false;\n")
patch("js/storage.js",
      "        redirectEngine.freeze();\n"
      "        vAPI.net.unsuspend();\n"
      "        filteringBehaviorChanged();\n",
      "        redirectEngine.freeze();\n"
      "        if ( suspended ) {\n"
      "            suspended = false;\n"
      "            vAPI.net.unsuspend();\n"
      "        }\n"
      "        filteringBehaviorChanged();\n")
patch("js/storage.js",
      "        if ( vAPI.Net.canSuspend() ) {\n"
      "            vAPI.net.suspend();\n"
      "        }\n",
      "        if ( vAPI.Net.canSuspend() && µb.readyToFilter ) {\n"
      "            vAPI.net.suspend();\n"
      "            suspended = true;\n"
      "        }\n")
patch("js/diff-updater.js",
      "const resolveURL = (path, url) => {\n",
      "const ardiaPatchAllowed = (patchPath, base, patchURL) => {\n"
      "    if ( typeof patchPath !== 'string' || /^(?:[a-z][a-z0-9+.-]*:|[\\\\/])/i.test(patchPath) ) { return false; }\n"
      "    let baseURL;\n"
      "    try { baseURL = new URL(base); } catch { return false; }\n"
      "    if ( patchURL.origin !== baseURL.origin ) { return false; }\n"
      "    const directory = baseURL.pathname.slice(0, baseURL.pathname.lastIndexOf('/') + 1);\n"
      "    const parent = directory.slice(0, directory.slice(0, -1).lastIndexOf('/') + 1) || '/';\n"
      "    return patchURL.pathname.startsWith(parent);\n"
      "};\n"
      "\n"
      "const resolveURL = (path, url) => {\n")
patch("js/diff-updater.js",
      "    const canonicalPatchURL = resolveURL(patchPath, patchURLs?.[0] || cdnURLs[0]);\n"
      "    if ( Boolean(canonicalPatchURL) === false ) { return; }\n"
      "    return canonicalPatchURL.href.replace(/#.*$/, '');\n",
      "    if ( typeof assetDetails.assetKey !== 'string' ) { return; }\n"
      "    const ardiaPatchTargets = [];\n"
      "    for ( const base of patchURLs || cdnURLs ) {\n"
      "        const patchURL = resolveURL(patchPath, base);\n"
      "        if ( patchURL === undefined ) { continue; }\n"
      "        if ( ardiaPatchAllowed(patchPath, base, patchURL) === false ) { continue; }\n"
      "        ardiaPatchTargets.push(patchURL.href.replace(/#.*$/, ''));\n"
      "    }\n"
      "    if ( ardiaPatchTargets.length === 0 ) { return; }\n"
      "    return [ assetDetails.assetKey, ...ardiaPatchTargets ].join('\\n');\n")
patch("js/diff-updater.js",
      "    return canonicalPatchURL && patches.has(canonicalPatchURL);\n",
      "    return Boolean(canonicalPatchURL) && patches.has(canonicalPatchURL);\n")
patch("js/diff-updater.js",
      "        const patchURL = resolveURL(patchPath, cdnURL);\n"
      "        if ( patchURL === undefined ) { continue; }\n",
      "        const patchURL = resolveURL(patchPath, cdnURL);\n"
      "        if ( patchURL === undefined ) { continue; }\n"
      "        if ( ardiaPatchAllowed(patchPath, cdnURL, patchURL) === false ) { continue; }\n")
patch("js/diff-updater.js",
      "        const response = await fetch(patchURL).catch(reason => {\n"
      "            console.error(reason, patchURL);\n"
      "        });\n"
      "        if ( response === undefined ) { continue; }\n"
      "        if ( response.status === 404 ) { break; }\n"
      "        if ( response.ok !== true ) { continue; }\n"
      "        const patchText = await response.text();\n",
      "        const controller = new AbortController();\n"
      "        const deadline = setTimeout(( ) => { controller.abort(); }, 30000);\n"
      "        const stop = ( ) => { clearTimeout(deadline); controller.abort(); };\n"
      "        const response = await fetch(patchURL, { signal: controller.signal, redirect: 'error' }).catch(reason => {\n"
      "            console.error(reason, patchURL);\n"
      "        });\n"
      "        const sameOrigin = response !== undefined && typeof response.url === 'string' &&\n"
      "            response.url.startsWith(patchURL.origin + '/');\n"
      "        if ( response === undefined || sameOrigin === false ) { stop(); continue; }\n"
      "        if ( response.status === 404 ) { stop(); break; }\n"
      "        if ( response.ok !== true ) { stop(); continue; }\n"
      "        const patchText = await response.text().catch(( ) => undefined);\n"
      "        clearTimeout(deadline);\n"
      "        if ( patchText === undefined ) { continue; }\n")
patch("js/storage.js",
      "            const match = /^[a-z]+/.exec(i18n.getUILanguage());\n"
      "            if ( match !== null ) {\n"
      "                re = new RegExp('\\\\b' + match[0] + '\\\\b');",
      "            const langs = new Set([ i18n.getUILanguage(), ...(self.navigator.languages || []) ]\n"
      "                .map(lang => (/^[a-z]+/.exec(lang) || [])[0]).filter(Boolean));\n"
      "            if ( langs.size !== 0 ) {\n"
      "                re = new RegExp('\\\\b(?:' + Array.from(langs).join('|') + ')\\\\b');")
patch("js/background.js", "        compiledMagic: 72,", "        compiledMagic: 174,")
patch("js/background.js", "        selfieMagic: 72,", "        selfieMagic: 174,")
for engine in ("Main", "ExtFilteringEngine", "NetFilteringEngine"):
    for call in ("toCache", "fromCache"):
        patch("js/storage.js", f"io.{call}('selfie/static{engine}'", f"io.{call}('selfie/staticArdia2{engine}'")
patch("js/storage.js",
      "            r = await Promise.all([\n"
      "                loadMain(),\n",
      "            if ( await loadMain() !== true ) { throw new Error('Filtering engine selfie main is not valid'); }\n"
      "            r = await Promise.all([\n"
      "                true,\n")
hiding_cleanup = r'''
const ardiaOldHidingRule = /^[a-z0-9.-]+##[^+^\s][^\n{}]*$/;
const ardiaOldHidingRuleLength = 1024;
const ardiaCosmeticRule = /^[^\s#]*#@?#[^+^\s]/;
const ardiaCodeFilter = /#@?#[+^]|#@?[$%]\??#/;
const ardiaCloserLine = /^(?:\*\/|[)\]"'])/;
const ardiaCodeOption = /\$(?:[^#]*,)?~?(?:redirect|redirect-rule|rewrite|replace|csp|removeparam|urlskip|uritransform|header|permissions|responseheader)(?:[=,]|$)/;

const ardiaRunsCode = part => {
    const line = part.trim();
    if ( line === '' || line.startsWith('!') ) { return false; }
    return ardiaCodeFilter.test(line) || ( line.includes('#') === false && ardiaCodeOption.test(line) );
};

const ardiaSelectorParses = selector => {
    try {
        document.createDocumentFragment().querySelector(selector);
        return true;
    } catch {
        return false;
    }
};

const ardiaSelectorOf = filter => filter.slice(filter.indexOf('##') + 2);

const ardiaStorableHidingRule = filter =>
    filter.length <= ardiaOldHidingRuleLength &&
    ardiaOldHidingRule.test(filter) &&
    ardiaSelectorParses(ardiaSelectorOf(filter));

const ardiaSelectorLeftOpen = filter => ardiaSelectorParses(ardiaSelectorOf(filter) + '##');

const ardiaPlainHidingRule = filter => ardiaStorableHidingRule(filter) && ardiaSelectorLeftOpen(filter) === false;

const ardiaOpensAcrossBreak = filter => {
    for ( let at = filter.indexOf('\r'); at !== -1; at = filter.indexOf('\r', at + 1) ) {
        if ( ardiaSelectorLeftOpen(filter.slice(0, at)) ) { return true; }
    }
    return false;
};

µb.ardiaCleanHidingRules = function(text, { countNeighbours = false } = {}) {
    const lines = text.split('\n');
    const bodyOf = line => line.endsWith('\r') ? line.slice(0, -1) : line;
    const inert = body => body.trim() === '' || body.trim().startsWith('!');
    const keepsWorking = body => inert(body) || ardiaPlainHidingRule(body.trim());
    const continues = i => i > 0 && i < lines.length && bodyOf(lines[i - 1]).endsWith(' \\') && lines[i].startsWith('    ');
    const headOf = i => {
        while ( continues(i) ) { i -= 1; }
        return i;
    };
    const logicalLine = i => {
        let at = headOf(i);
        let line = bodyOf(lines[at]);
        while ( continues(at + 1) ) {
            at += 1;
            line = line.slice(0, -2).trim() + bodyOf(lines[at]).trim();
        }
        return line;
    };
    let spans = 0;
    let disabled = 0;
    const toDisable = new Set();
    for ( let i = 0; i < lines.length; i++ ) {
        const body = bodyOf(lines[i]);
        const filter = body.trim();
        if ( filter.includes('\r') ) {
            const parts = body.split('\r');
            const opened = ardiaStorableHidingRule(filter) && ardiaOpensAcrossBreak(filter);
            const carriesCode = ardiaOldHidingRule.test(parts[0].trim()) && parts.slice(1).some(ardiaRunsCode);
            if ( opened === false && carriesCode === false ) { continue; }
            spans += 1;
            const edited = parts.map(part => {
                const off = opened ? keepsWorking(part) === false : ardiaRunsCode(part);
                if ( off === false ) { return part; }
                disabled += 1;
                return '! ' + part;
            });
            lines[i] = edited.join('\r') + lines[i].slice(body.length);
            continue;
        }
        if ( ardiaStorableHidingRule(filter) === false || ardiaSelectorLeftOpen(filter) === false ) { continue; }
        let joined = filter;
        let end = i;
        let endOpen = true;
        for ( let j = i + 1; j < lines.length; j++ ) {
            const next = bodyOf(lines[j]);
            if ( next.includes('\r') ) { break; }
            joined += '\r' + next;
            if ( joined.length > ardiaOldHidingRuleLength ) { break; }
            if ( ardiaStorableHidingRule(joined) === false ) { continue; }
            end = j;
            endOpen = ardiaSelectorLeftOpen(joined);
        }
        spans += 1;
        toDisable.add(i);
        if ( endOpen === false ) {
            for ( let j = i + 1; j <= end; j++ ) {
                const line = bodyOf(lines[j]).trim();
                if ( ardiaCloserLine.test(line) || ardiaRunsCode(logicalLine(j)) ) { toDisable.add(j); }
            }
        }
        i = end;
    }
    const heads = new Set([...toDisable].map(headOf));
    for ( const i of heads ) {
        if ( inert(bodyOf(lines[i])) ) { continue; }
        lines[i] = '! ' + lines[i];
        disabled += 1;
    }
    let neighbours = 0;
    if ( countNeighbours ) {
        const plain = new Map();
        const plainAt = i => {
            if ( i < 0 || i >= lines.length ) { return false; }
            if ( plain.has(i) === false ) { plain.set(i, ardiaPlainHidingRule(bodyOf(lines[i]).trim())); }
            return plain.get(i);
        };
        for ( let i = 0; i < lines.length; i++ ) {
            const body = bodyOf(lines[i]);
            if ( inert(body) || ardiaCosmeticRule.test(body.trim()) ) { continue; }
            if ( plainAt(i - 1) || plainAt(i + 1) ) { neighbours += 1; }
        }
    }
    return { text: lines.join('\n'), spans, disabled, neighbours };
};
'''
patch("js/storage.js",
      "µb.saveUserFilters = function(content) {\n",
      hiding_cleanup.lstrip("\n") +
      "\n"
      "let ardiaCleanupGate = Promise.resolve();\n"
      "\n"
      "const ardiaBackUpFilters = async text => {\n"
      "    const key = 'ardiaSplitHidingRulesBackups';\n"
      "    const bin = await vAPI.storage.get(key);\n"
      "    const backups = Array.isArray(bin?.[key]) ? bin[key] : [];\n"
      "    if ( backups.includes(text) ) { return true; }\n"
      "    await vAPI.storage.set({ [key]: [...backups, text] });\n"
      "    const stored = (await vAPI.storage.get(key))?.[key];\n"
      "    return Array.isArray(stored) && stored.includes(text) && backups.every(previous => stored.includes(previous));\n"
      "};\n"
      "\n"
      "const ardiaAddToCount = async (key, n) => {\n"
      "    const bin = await vAPI.storage.get(key);\n"
      "    const before = bin instanceof Object && Number.isInteger(bin[key]) ? bin[key] : 0;\n"
      "    await vAPI.storage.set({ [key]: before + n });\n"
      "};\n"
      "\n"
      "const ardiaCleanupDeadlineMs = 15000;\n"
      "\n"
      "const ardiaNoteCleanup = (neighbours, spans, disabled) => {\n"
      "    (async ( ) => {\n"
      "        const seen = await vAPI.storage.get('ardiaHidingRulesNextToScriptRules');\n"
      "        if ( seen?.ardiaHidingRulesNextToScriptRules !== neighbours ) {\n"
      "            await vAPI.storage.set({ ardiaHidingRulesNextToScriptRules: neighbours });\n"
      "        }\n"
      "        if ( spans === 0 && disabled === 0 ) { return; }\n"
      "        await ardiaAddToCount('ardiaSplitHidingRulesRemoved', spans);\n"
      "        await ardiaAddToCount('ardiaHidingRulesQuarantined', disabled);\n"
      "    })().catch(reason => ubolog(reason));\n"
      "};\n"
      "\n"
      "const ardiaCleanUserFilters = async function(cutoff) {\n"
      "    try {\n"
      "        const details = await io.get(µb.userFiltersPath);\n"
      "        if ( details instanceof Object === false || typeof details.content !== 'string' ) { return; }\n"
      "        const { text, spans, disabled, neighbours } = µb.ardiaCleanHidingRules(details.content, { countNeighbours: true });\n"
      "        if ( text === details.content ) {\n"
      "            ardiaNoteCleanup(neighbours, 0, 0);\n"
      "            return;\n"
      "        }\n"
      "        µb.selfieManager.destroy();\n"
      "        µb.removeCompiledFilterList(µb.userFiltersPath);\n"
      "        if ( await ardiaBackUpFilters(details.content) === false ) {\n"
      "            ubolog('Saved Hide Element rules could not be backed up before cleanup');\n"
      "            return;\n"
      "        }\n"
      "        if ( cutoff.passed ) {\n"
      "            ubolog('Saved Hide Element rules were left as they were: the cleanup ran out of time');\n"
      "            return;\n"
      "        }\n"
      "        await io.put(µb.userFiltersPath, text);\n"
      "        const after = await io.get(µb.userFiltersPath);\n"
      "        if ( after instanceof Object === false || after.content !== text ) {\n"
      "            ubolog('Saved Hide Element rules that need cleanup are still stored');\n"
      "            return;\n"
      "        }\n"
      "        ardiaNoteCleanup(neighbours, spans, disabled);\n"
      "        ubolog(`Commented out ${disabled} lines of ${spans} saved filters Hide Element could not have written`);\n"
      "    } catch (reason) {\n"
      "        ubolog(reason);\n"
      "    }\n"
      "};\n"
      "\n"
      "µb.ardiaRemoveSplitHidingRules = function() {\n"
      "    const cutoff = { passed: false };\n"
      "    const cleanup = ardiaCleanupGate.then(( ) => ardiaCleanUserFilters(cutoff));\n"
      "    const deadline = new Promise(resolve => {\n"
      "        setTimeout(( ) => {\n"
      "            cutoff.passed = true;\n"
      "            resolve();\n"
      "        }, ardiaCleanupDeadlineMs);\n"
      "    });\n"
      "    ardiaCleanupGate = Promise.race([ cleanup, deadline ]);\n"
      "    return ardiaCleanupGate;\n"
      "};\n"
      "\n"
      "µb.saveUserFilters = async function(content) {\n"
      "    await ardiaCleanupGate;\n")
patch("js/storage.js",
      "µb.loadUserFilters = function() {\n"
      "    return io.get(this.userFiltersPath);\n",
      "µb.loadUserFilters = async function() {\n"
      "    await ardiaCleanupGate;\n"
      "    return io.get(this.userFiltersPath);\n")
patch("js/storage.js",
      "µb.compileFilters = function(rawText, details = {}) {\n",
      "µb.compileFilters = function(rawText, details = {}) {\n"
      "    if ( details.assetKey === µb.userFiltersPath && typeof rawText === 'string' ) {\n"
      "        rawText = µb.ardiaCleanHidingRules(rawText).text;\n"
      "    }\n")
list_fixes = r'''
const ardiaListFixes = new Map([
    [ 'ublock-filters', [
        'gumtree.com##html > ins[style*="left:-9999px"][style*="top:-9999px"]:style(display: block !important; visibility: visible !important; height: 250px !important;)',
        'gumtree.com##+js(nostif, /isConnected.*offsetHeight/)',
    ] ],
]);

µb.ardiaWithListFixes = function(rawText, assetKey) {
    const fixes = ardiaListFixes.get(assetKey);
    if ( fixes === undefined || typeof rawText !== 'string' ) { return rawText; }
    return `${rawText}\n${fixes.join('\n')}\n`;
};
'''
patch("js/storage.js",
      "µb.compileFilters = function(rawText, details = {}) {\n",
      list_fixes.lstrip("\n") +
      "\n"
      "µb.compileFilters = function(rawText, details = {}) {\n"
      "    rawText = µb.ardiaWithListFixes(rawText, details.assetKey);\n")
patch("js/start.js",
      "    // Prime the filtering engines before first use.\n",
      "    await µb.ardiaRemoveSplitHidingRules();\n"
      "\n"
      "    // Prime the filtering engines before first use.\n")
patch("js/make-scriptlets.js",
      "    const entry = { name: funcName, code, world: details.world ?? 'MAIN',\n"
      "        requiresTrust: details.requiresTrust === true,\n"
      "    };\n",
      "    const entry = { name: funcName, code, world: details.world ?? 'MAIN',\n"
      "        requiresTrust: details.requiresTrust === true,\n"
      "        priority: details.priority ?? 0,\n"
      "    };\n")
patch("js/make-scriptlets.js",
      "            dependencies: scriptlet.dependencies,\n"
      "            requiresTrust: scriptlet.requiresTrust === true,\n"
      "        };\n",
      "            dependencies: scriptlet.dependencies,\n"
      "            requiresTrust: scriptlet.requiresTrust === true,\n"
      "            priority: scriptlet.priority ?? 0,\n"
      "        };\n")
patch("js/make-scriptlets.js",
      "    arglists: new Map([['',0]]),\n",
      "    arglists: new Map([['',0]]),\n"
      "    priorities: new Map(),\n")
patch("js/make-scriptlets.js",
      "    const arglistIndex = worldDetails.arglists.get(arglistKey);\n",
      "    const arglistIndex = worldDetails.arglists.get(arglistKey);\n"
      "    if ( resourceEntry.priority ) {\n"
      "        worldDetails.priorities.set(arglistIndex, resourceEntry.priority);\n"
      "    }\n")
patch("js/make-scriptlets.js",
      "        content = safeReplace(content, 'self.$hasRegexes$', JSON.stringify(scriptletFromRegexes.length !== 0));\n",
      "        content = safeReplace(content, 'self.$hasRegexes$', JSON.stringify(scriptletFromRegexes.length !== 0));\n"
      "        content = safeReplace(content,\n"
      "            'self.$scriptletArglistPriorities$',\n"
      "            JSON.stringify(Object.fromEntries(worldDetails.priorities))\n"
      "        );\n")
patch("js/scriptlet.template.js",
      "    const { functionRefs } = scriptletGlobals;\n"
      "    for ( const ref of todo ) {\n",
      "    const { functionRefs } = scriptletGlobals;\n"
      "    const priorities = self.$scriptletArglistPriorities$;\n"
      "    const byPriority = (a, b) => (priorities[b] ?? 0) - (priorities[a] ?? 0);\n"
      "    for ( const ref of Array.from(todo).sort(byPriority) ) {\n")
patch("js/resources/proxy-apply.js",
      "        proxyToStringFn.nativeToString = Function.prototype.toString;\n",
      "        proxyToStringFn.nativeToString = Function.prototype.toString;\n"
      "        const reflectApply = Reflect.apply;\n"
      "        const getProto = Reflect.getPrototypeOf;\n"
      "        const setProto = Reflect.setPrototypeOf;\n"
      "        const NativeTypeError = TypeError;\n")
patch("js/resources/proxy-apply.js",
      "                return proxyToStringFn.nativeToString.call(proxied);\n"
      "            }\n"
      "        });\n",
      "                return reflectApply(proxyToStringFn.nativeToString, proxied, []);\n"
      "            },\n"
      "            setPrototypeOf(target, next) {\n"
      "                let link = next;\n"
      "                for ( let hops = 0; link !== null; hops++ ) {\n"
      "                    if ( hops === 4096 || link === proxiedToString || link === target ) {\n"
      "                        throw new NativeTypeError('Cyclic __proto__ value');\n"
      "                    }\n"
      "                    try { link = getProto(link); } catch { break; }\n"
      "                }\n"
      "                return setProto(target, next);\n"
      "            }\n"
      "        });\n")
patch("js/resources/proxy-apply.js",
      "        proxyApplyFn.isCtor = new Map();\n"
      "        proxyApplyFn.proxies = new WeakMap();\n",
      "        proxyApplyFn.isCtor = new Map();\n"
      "        proxyApplyFn.proxies = new WeakMap();\n"
      "        proxyApplyFn.reflectApply = Reflect.apply;\n"
      "        proxyApplyFn.getProto = Reflect.getPrototypeOf;\n"
      "        proxyApplyFn.setProto = Reflect.setPrototypeOf;\n"
      "        proxyApplyFn.TypeError = TypeError;\n"
      "        proxyApplyFn.cyclesBack = (next, wrapper, wrapped) => {\n"
      "            let link = next;\n"
      "            for ( let hops = 0; link !== null; hops++ ) {\n"
      "                if ( hops === 4096 || link === wrapper || link === wrapped ) { return true; }\n"
      "                try { link = proxyApplyFn.getProto(link); } catch { return false; }\n"
      "            }\n"
      "            return false;\n"
      "        };\n")
patch("js/resources/proxy-apply.js",
      "                    return proxyApplyFn.nativeToString.call(proxied);\n"
      "                }\n"
      "            });\n",
      "                    return proxyApplyFn.reflectApply(proxyApplyFn.nativeToString, proxied, []);\n"
      "                },\n"
      "                setPrototypeOf(target, next) {\n"
      "                    if ( proxyApplyFn.cyclesBack(next, proxiedToString, target) ) {\n"
      "                        throw new proxyApplyFn.TypeError('Cyclic __proto__ value');\n"
      "                    }\n"
      "                    return proxyApplyFn.setProto(target, next);\n"
      "                }\n"
      "            });\n")
patch("js/resources/proxy-apply.js",
      "    const proxyDetails = {\n"
      "        apply(target, thisArg, args) {\n"
      "            return handler(proxyApplyFn.ApplyContext.factory(target, thisArg, args));\n"
      "        }\n"
      "    };\n",
      "    const proxyDetails = {\n"
      "        apply(target, thisArg, args) {\n"
      "            return handler(proxyApplyFn.ApplyContext.factory(target, thisArg, args));\n"
      "        },\n"
      "        setPrototypeOf(target, next) {\n"
      "            if ( proxyApplyFn.cyclesBack(next, proxiedTarget, target) ) {\n"
      "                throw new proxyApplyFn.TypeError('Cyclic __proto__ value');\n"
      "            }\n"
      "            return proxyApplyFn.setProto(target, next);\n"
      "        }\n"
      "    };\n")
patch("js/contentscript.js",
      "        vAPI.messaging.send('contentscript', {\n"
      "            what: 'shouldRenderNoscriptTags',\n"
      "        });\n",
      "        if ( document.getElementsByTagName('noscript').length !== 0 ) {\n"
      "            vAPI.messaging.send('contentscript', {\n"
      "                what: 'shouldRenderNoscriptTags',\n"
      "            });\n"
      "        }\n")
patch("js/start.js",
      "µb.isReadyPromise = (async function start() {\n",
      "let ardiaFilteringReady;\n"
      "µb.ardiaFilteringReady = new Promise(resolve => { ardiaFilteringReady = resolve; });\n"
      "\n"
      "µb.isReadyPromise = (async function start() {\n")
patch("js/start.js",
      "    µb.readyToFilter = true;\n",
      "    µb.readyToFilter = true;\n"
      "    ardiaFilteringReady();\n")
patch("js/messaging.js",
      "    case 'getLists':\n"
      "        return µb.isReadyPromise.then(( ) => {\n",
      "    case 'getLists':\n"
      "        return µb.ardiaFilteringReady.then(( ) => {\n")
patch("js/start.js",
      "µb.isReadyPromise = (async function start() {\n"
      "    try {\n",
      "const ardiaSeedFromPackage = async ( ) => {\n"
      "    try {\n"
      "        const stored = await vAPI.storage.get('version');\n"
      "        if ( stored instanceof Object && stored.version !== undefined ) { return; }\n"
      "        const response = await fetch('/ardia-seed/storage.json').catch(( ) => undefined);\n"
      "        if ( response === undefined || response.ok !== true ) { return; }\n"
      "        const seed = await response.json();\n"
      "        if ( seed instanceof Object === false || seed.storage instanceof Object === false ) { return; }\n"
      "        if ( seed.storage.version !== vAPI.app.version ) { return; }\n"
      "        const env = vAPI.webextFlavor.env.slice().sort().join(' ');\n"
      "        if ( Array.isArray(seed.env) === false || seed.env.slice().sort().join(' ') !== env ) { return; }\n"
      "        const selected = seed.storage.selectedFilterLists;\n"
      "        if ( Array.isArray(selected) === false ) { return; }\n"
      "        const assets = await fetch('/assets/assets.json').then(r => r.json());\n"
      "        for ( const [ key, list ] of Object.entries(assets) ) {\n"
      "            if ( list.content !== 'filters' || list.off !== true ) { continue; }\n"
      "            if ( µb.listMatchesEnvironment(list) && selected.includes(key) === false ) { return; }\n"
      "        }\n"
      "        await cacheStorage.seedFilteringEngines(seed.storage);\n"
      "        ubolog(`Storage seeded from the package ${Date.now()-vAPI.T0} ms after launch`);\n"
      "    } catch (reason) {\n"
      "        ubolog(reason);\n"
      "    }\n"
      "};\n"
      "\n"
      "µb.isReadyPromise = (async function start() {\n"
      "    try {\n"
      "        await ardiaSeedFromPackage();\n")
patch("js/hntrie.js",
      "        const buf32 = this.buf32.subarray(0, this.buf32[CHAR1_SLOT] + 3 >>> 2);\n",
      "        const buf32 = this.buf32.slice(0, this.buf32[CHAR1_SLOT] + 3 >>> 2);\n")
patch("js/biditrie.js",
      "class BidiTrieContainer {",
      r"""const popcount = v => {
    v -= v >>> 1 & 0x55555555;
    v = (v & 0x33333333) + (v >>> 2 & 0x33333333);
    return Math.imul(v + (v >>> 4) & 0x0F0F0F0F, 0x01010101) >>> 24;
};

class BidiTrieContainer {""")
patch("js/biditrie.js",
      "    fromSelfie(selfie) {",
      r"""    toPackedSelfie(extraFrom, dataOf, slots) {
        const buf32 = this.buf32;
        const buf8 = this.buf8;
        const char0 = buf32[CHAR0_SLOT];
        const charLen = buf32[CHAR1_SLOT] - char0;
        const icell0 = TRIE0_START >>> 2;
        const ncells = ((buf32[TRIE1_SLOT] >>> 2) - icell0) / 3;
        const offs = new Uint32Array(ncells);
        for ( let i = 0; i < ncells; i++ ) {
            const v = buf32[icell0 + i*3 + SEGMENT_INFO];
            if ( v <= 1 || v > BCELL_EXTRA_MAX ) {
                offs[i] = v & 0x00FFFFFF;
                continue;
            }
            offs[i] = extraFrom(v);
            if ( offs[i] > BCELL_EXTRA_MAX ) { throw new RangeError(); }
        }
        const data = dataOf();
        const n = ncells + slots.length;
        if ( n > 0x0FFFFFFF ) { throw new RangeError(); }
        const lenOf = i => i < ncells
            ? buf32[icell0 + i*3 + SEGMENT_INFO] >>> 24
            : data[slots[i-ncells]+1];
        const offOf = i => i < ncells ? offs[i] : data[slots[i-ncells]];
        const tableMask = (1 << (33 - Math.clz32(n))) - 1;
        const table = new Int32Array(tableMask + 1);
        const live = new Int32Array((charLen >>> 5) + 1);
        for ( let i = 0; i < n; i++ ) {
            const len = lenOf(i);
            if ( len === 0 ) { continue; }
            const off = offOf(i);
            if ( off < 0 || len < 0 || off > charLen - len ) {
                throw new RangeError();
            }
            const p0 = char0 + off;
            const p1 = p0 + len;
            let h = 0x811C9DC5 ^ len;
            for ( let p = p0; p < p1; p++ ) {
                h = Math.imul(h ^ buf8[p], 0x01000193);
            }
            let k = (h ^ h >>> 16) & tableMask;
            for (;;) {
                const j = table[k] - 1;
                if ( j === -1 ) {
                    table[k] = i + 1;
                    for ( let p = off; p < off + len; p++ ) {
                        live[p >>> 5] |= 1 << (p & 31);
                    }
                    break;
                }
                if ( lenOf(j) === len ) {
                    let a = char0 + offOf(j), b = p0;
                    while ( b !== p1 && buf8[a] === buf8[b] ) { a += 1; b += 1; }
                    if ( b === p1 ) {
                        if ( i < ncells ) {
                            offs[i] = offOf(j);
                        } else {
                            data[slots[i-ncells]] = offOf(j);
                        }
                        break;
                    }
                }
                k = (k + 1) & tableMask;
            }
        }
        const rank = new Int32Array(live.length);
        let w = 0;
        for ( let iw = 0; iw < live.length; iw++ ) {
            rank[iw] = w;
            w += popcount(live[iw]);
        }
        const char1 = char0 + w;
        const packed = new Uint32Array(char1 + 3 >>> 2);
        const packed8 = new Uint8Array(packed.buffer);
        packed8.set(buf8.subarray(0, char0));
        for ( let iw = 0; iw < live.length; iw++ ) {
            const p = char0 + (iw << 5);
            let q = char0 + rank[iw];
            for ( let bits = live[iw]; bits !== 0; bits &= bits - 1 ) {
                packed8[q++] = buf8[p + 31 - Math.clz32(bits & -bits)];
            }
        }
        const remap = off =>
            rank[off >>> 5] + popcount(live[off >>> 5] & (1 << (off & 31)) - 1);
        for ( let i = 0; i < ncells; i++ ) {
            const len = lenOf(i);
            packed[icell0 + i*3 + SEGMENT_INFO] = len === 0
                ? offs[i]
                : len << 24 | remap(offs[i]);
        }
        for ( let i = ncells; i < n; i++ ) {
            data[slots[i-ncells]] = remap(offOf(i));
        }
        packed[CHAR1_SLOT] = char1;
        return {
            version: VERSION,
            buf32: packed,
            checksum: i32Checksum(packed),
        };
    }

    fromSelfie(selfie) {""")
patch("js/biditrie.js",
      "        const buf32 = this.buf32.subarray(0, this.buf32[CHAR1_SLOT] + 3 >>> 2);\n",
      "        const buf32 = this.buf32.slice(0, this.buf32[CHAR1_SLOT] + 3 >>> 2);\n")
for name, words in (
    ("FilterPatternAny", 1),
    ("FilterImportant", 1),
    ("FilterPatternPlain", 4),
    ("FilterPatternGeneric", 5),
    ("FilterAnchorHnLeft", 4),
    ("FilterAnchorLeft", 1),
    ("FilterAnchorRight", 1),
    ("FilterTrailingSeparator", 1),
    ("FilterRegex", 5),
    ("FilterMethod", 3),
    ("FilterNotType", 2),
    ("FilterDomainHit", 3),
    ("FilterDomainHitSet", 7),
    ("FilterDomainRegexHit", 2),
    ("FilterModifier", 4),
    ("FilterHostnameDict", 4),
    ("FilterStrictParty", 2),
    ("FilterOnHeaders", 2),
    ("FilterIPAddress", 2),
    ("FilterMessage", 3),
):
    header = f"class {name} {{\n"
    patch("js/static-net-filtering.js", header, header + f"    static dataLength = {words};\n\n")
patch("js/static-net-filtering.js",
      "        const idata = filterDataAllocLen(4);\n        filterData[idata+0] = FilterBucket.fid;",
      r"""        const icollection = FilterCollection.create();
        const idata = filterDataAllocLen(4);
        filterData[idata+0] = FilterBucket.fid;""")
patch("js/static-net-filtering.js",
      "filterData[idata+1] = FilterCollection.create();    ",
      "filterData[idata+1] = icollection;                  ")
patch("js/static-net-filtering.js",
      "StaticNetFilteringEngine.prototype.toSelfie =",
      r"""const filterDataPack = bitsToBucket => {
    const src = filterData;
    const end = filterDataWritePtr;
    if ( end >= 0x40000000 ) { throw new RangeError(); }
    let dst = new Int32Array(Math.min(end, FILTER_DATA_PAGE_SIZE));
    const moved = new Int32Array(end);
    let interned = new Int32Array(1024);
    let internedCount = 0;
    const charSlots = [];
    const iseqs = [];
    let ptr = 2;
    const alloc = len => {
        if ( (len > 0 && ptr + len <= end) === false ) {
            throw new RangeError();
        }
        if ( ptr + len > dst.length ) {
            const grown = new Int32Array(
                Math.min(end, Math.max(ptr + len, dst.length * 2))
            );
            grown.set(dst.subarray(0, ptr));
            dst = grown;
        }
        ptr += len;
        return ptr - len;
    };
    const copy = (idata, len) => {
        const inew = alloc(len);
        dst.set(src.subarray(idata, idata+len), inew);
        return inew;
    };
    const pair = (a, b) => {
        const inew = alloc(2);
        dst[inew+0] = a;
        dst[inew+1] = b;
        return inew;
    };
    const internSlot = (a, b, mask) => {
        const h = Math.imul(Math.imul(a, 0x9E3779B1) ^ b, 0x85EBCA6B);
        return (h ^ h >>> 16) & mask;
    };
    const intern = (a, b, header) => {
        const mask = interned.length - 1;
        let k = internSlot(a, b, mask);
        for (;;) {
            const v = interned[k];
            if ( v === 0 ) { break; }
            const idata = header ? ~v : v;
            if ( idata > 0 && dst[idata] === a && dst[idata+1] === b ) {
                return idata;
            }
            k = (k + 1) & mask;
        }
        const idata = pair(a, b);
        interned[k] = header ? ~idata : idata;
        internedCount += 1;
        if ( internedCount * 2 > interned.length ) {
            const old = interned;
            interned = new Int32Array(old.length * 2);
            const grownMask = interned.length - 1;
            for ( const v of old ) {
                if ( v === 0 ) { continue; }
                const iold = v < 0 ? ~v : v;
                let j = internSlot(dst[iold], dst[iold+1], grownMask);
                while ( interned[j] !== 0 ) { j = (j + 1) & grownMask; }
                interned[j] = v;
            }
        }
        return idata;
    };
    const copySequence = (iseq, frozen) => {
        const base = iseqs.length;
        while ( iseq !== 0 && moved[iseq] === 0 ) {
            iseqs.push(iseq);
            iseq = src[iseq+1];
        }
        let inext = moved[iseq];
        while ( iseqs.length !== base ) {
            const inode = iseqs.pop();
            const iunit = copyUnit(src[inode+0]);
            inext = frozen ? intern(iunit, inext, false) : pair(iunit, inext);
            moved[inode] = inext;
        }
        return inext;
    };
    const copyUnit = iunit => {
        if ( (iunit > 1 && iunit < end) === false ) { throw new RangeError(); }
        let inew = moved[iunit];
        if ( inew !== 0 ) { return inew; }
        const fc = filterClasses[src[iunit+0]];
        switch ( fc ) {
        case FilterCollection:
            inew = pair(src[iunit+0], copySequence(src[iunit+1], false));
            break;
        case FilterCompositeAll:
        case FilterDomainHitAny: {
            const iseq = copySequence(src[iunit+1], true);
            inew = filterIsBidiTrieable(iunit)
                ? pair(src[iunit+0], iseq)
                : intern(src[iunit+0], iseq, true);
            break;
        }
        case FilterBucket: {
            const icollection = copyUnit(src[iunit+1]);
            inew = copy(iunit, 4);
            dst[inew+1] = icollection;
            dst[inew+3] = 0;
            break;
        }
        case FilterBucketIfOriginHits:
        case FilterBucketIfRegexHits: {
            const ibucket = copyUnit(src[iunit+1]);
            const itest = fc === FilterBucketIfOriginHits
                ? copyUnit(src[iunit+2])
                : src[iunit+2];
            inew = copy(iunit, 3);
            dst[inew+1] = ibucket;
            dst[inew+2] = itest;
            break;
        }
        case FilterPlainTrie:
            inew = copy(iunit, 3);
            dst[inew+2] = 0;
            break;
        default:
            if ( fc === undefined ) { throw new RangeError(); }
            inew = copy(iunit, fc.dataLength);
            if ( fc.hasCharRef === true ) { charSlots.push(inew + 1); }
            break;
        }
        moved[iunit] = inew;
        return inew;
    };
    const buckets = new Map();
    for ( const [ bits, bucket ] of bitsToBucket ) {
        const packed = new Map();
        for ( const [ tokenHash, iunit ] of bucket ) {
            packed.set(tokenHash, copyUnit(iunit));
        }
        buckets.set(bits, packed);
    }
    const trie = bidiTrie.toPackedSelfie(
        iseq => copySequence(iseq, true),
        ( ) => dst,
        charSlots
    );
    return {
        bitsToBucket: buckets,
        bidiTrie: trie,
        filterData: dst.slice(0, ptr),
    };
};

StaticNetFilteringEngine.prototype.toSelfie =""")
patch("js/static-net-filtering.js",
      "StaticNetFilteringEngine.prototype.fromSelfie =",
      r"""const validFilterBuckets = bitsToBucket => {
    const pending = [];
    const enqueue = iunit => {
        const fc = filterGetClass(iunit);
        if ( fc === FilterBucket ) {
            pending.push(iunit);
        } else if ( fc === FilterBucketIfOriginHits || fc === FilterBucketIfRegexHits ) {
            pending.push(filterData[iunit+1]);
        }
        return fc !== undefined;
    };
    let remaining = filterDataWritePtr;
    for ( const bucket of bitsToBucket.values() ) {
        for ( const iunit of bucket.values() ) {
            if ( enqueue(iunit) === false ) { return false; }
        }
        while ( pending.length !== 0 ) {
            const iunit = pending.pop();
            if ( filterGetClass(iunit) !== FilterBucket ) { return false; }
            const collection = filterData[iunit+1];
            if ( filterGetClass(collection) !== FilterCollection ) { return false; }
            let left = filterData[iunit+2];
            let i = filterData[collection+1];
            while ( i !== 0 ) {
                if ( --left < 0 || i < 2 || i+1 >= filterDataWritePtr ) { return false; }
                if ( --remaining < 0 || enqueue(filterData[i]) === false ) { return false; }
                i = filterData[i+1];
            }
            if ( left !== 0 ) { return false; }
        }
    }
    return true;
};

StaticNetFilteringEngine.prototype.fromSelfie =""")
patch("js/static-net-filtering.js",
      "    this.bitsToBucket = selfie.bitsToBucket;\n",
      r"""    this.bitsToBucket = selfie.bitsToBucket;
    if ( validFilterBuckets(this.bitsToBucket) === false ) { return false; }
""")
patch("js/static-net-filtering.js",
      "    if ( results.slice(1).every(v => v === true) === false ) { return false; }\n",
      "    if ( results.every(v => v === true) === false ) { return false; }\n")
patch("js/static-net-filtering.js",
      r"""        bidiTrie: bidiTrie.toSelfie(),
        filterData: filterDataToSelfie(),
        filterRefs: filterRefsToSelfie(),
""",
      r"""        filterRefs: structuredClone(filterRefsToSelfie()),
        ...packed,
""")
patch("js/static-net-filtering.js",
      "        bitsToBucket: this.bitsToBucket,\n",
      "")
patch("js/static-net-filtering.js",
      r"""        origHNTrieContainer.optimize()
    );
""",
      r"""        origHNTrieContainer.optimize()
    );
    let packed;
    try {
        packed = filterDataPack(this.bitsToBucket);
    } catch (error) {
        if ( error instanceof RangeError === false ) { throw error; }
        const buckets = new Map();
        for ( const [ bits, bucket ] of this.bitsToBucket ) {
            buckets.set(bits, new Map(bucket));
        }
        packed = {
            bitsToBucket: buckets,
            bidiTrie: bidiTrie.toSelfie(),
            filterData: filterDataToSelfie(),
        };
    }
""")
patch("js/static-net-filtering.js",
      "        return this.knownTokens;\n",
      "        return this.knownTokens.slice();\n")
patch("js/static-net-filtering.js",
      "registerFilterClass(FilterMessage);\n",
      r"""FilterMessage.hasCharRef = true;

registerFilterClass(FilterMessage);
""")
patch("js/static-net-filtering.js",
      "        filterData[idata+1] = filterSequenceAdd(iunit, filterData[idata+1]);\n",
      r"""        const iseq = filterSequenceAdd(iunit, filterData[idata+1]);
        filterData[idata+1] = iseq;
""")
patch("js/static-net-filtering.js",
      "FilterRegex.isSlow = true;\n",
      r"""FilterRegex.isSlow = true;
FilterRegex.hasCharRef = true;
""")
patch("js/static-net-filtering.js",
      "FilterPatternGeneric.isSlow = true;\n",
      r"""FilterPatternGeneric.isSlow = true;
FilterPatternGeneric.hasCharRef = true;
""")
patch("js/static-net-filtering.js",
      "FilterPatternPlain.isPatternPlain = true;\n",
      r"""FilterPatternPlain.isPatternPlain = true;
FilterPatternPlain.hasCharRef = true;
""")
patch("js/static-net-filtering.js",
      "    filterData = selfie;\n",
      r"""    if ( selfie[1] !== 0 ) { return false; }
    filterData = selfie;
""")
patch("js/static-net-filtering.js",
      "    filterData.subarray(0, filterDataWritePtr);\n",
      "    filterData.slice(0, filterDataWritePtr);\n")
patch("js/s14e-serializer.js",
      "        const str = _deserialize();\n",
      "        const str = _deserialize(false);\n")
patch("js/s14e-serializer.js",
      "        return readStr.slice(beg, readPtr);\n",
      r"""        const s = readStr.slice(beg, readPtr);
        return detach && size >= SLICED_STRING_MIN_LENGTH && size * 2 < readEnd
            ? (' ' + s).slice(1)
            : s;
""")
patch("js/s14e-serializer.js",
      "const _deserialize = ( ) => {\n",
      "const _deserialize = (detach = true) => {\n")
patch("js/s14e-serializer.js",
      "const FAILMARK = Number.MAX_SAFE_INTEGER;\n",
      r"""const FAILMARK = Number.MAX_SAFE_INTEGER;
const SLICED_STRING_MIN_LENGTH = 13;
""")
PY
  [ -d "$ubo/ext" ] && mv "$ubo/ext" "$ubo/ext.old"
  mv "$ubo/ext.new" "$ubo/ext"
  rm -rf "$ubo/ext.old"
  echo "$stamp" > "$ubo/.version"
fi
