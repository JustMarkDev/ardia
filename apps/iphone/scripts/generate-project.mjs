#!/usr/bin/env node
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const PROJECT = join(ROOT, "Ardia.xcodeproj");
const TEAM = "U5L5T3NGVV";
const DEPLOYMENT = "26.0";
const TOOLS = "2720";
const FEATURES = ["ArdiaBrowsing", "ArdiaDuo", "ArdiaWeb", "ArdiaSearch", "ArdiaStart", "ArdiaDeck", "ArdiaLibrary", "ArdiaPageMenu", "ArdiaSettings", "ArdiaOnboarding"];
const IDENTITIES = {
  isolated: { bundleRoot: "com.shivamhwp.ardiarust", appGroup: "group.com.shivamhwp.ardiarust", urlScheme: "ardiarust", displayName: "Ardia Rust" },
  replacement: { bundleRoot: "com.ardia.browser.ios", appGroup: "group.com.ardia.browser.ios", urlScheme: "ardia", displayName: "Ardia" },
  fixture: { bundleRoot: "com.shivamhwp.ardiaupgrade", appGroup: "group.com.shivamhwp.ardiaupgrade", urlScheme: "ardiaupgrade", displayName: "Ardia Upgrade" },
};
const DEFAULT_IDENTITY = "isolated";
const TEST_TARGETS = ["ArdiaDesignTests", "ArdiaShellTests", "ArdiaWebTests", "ArdiaPageMenuTests", "ArdiaSettingsTests", "ArdiaOnboardingTests", "ArdiaSystemTests"];

const id = (...parts) => createHash("sha256").update(parts.join("/")).digest("hex").slice(0, 24).toUpperCase();

const extensionSettings = {
  APPLICATION_EXTENSION_API_ONLY: "YES",
  GENERATE_INFOPLIST_FILE: "YES",
  INFOPLIST_KEY_NSHumanReadableCopyright: "",
  LD_RUNPATH_SEARCH_PATHS: "$(inherited) @executable_path/Frameworks @executable_path/../../Frameworks",
  SKIP_INSTALL: "YES",
};

const targets = [
  {
    name: "Ardia",
    folder: "App",
    product: "Ardia.app",
    fileType: "wrapper.application",
    productType: "com.apple.product-type.application",
    packages: ["ArdiaDesign", "ArdiaShell", "ArdiaSystem", "ArdiaIntegration", ...FEATURES],
    runtimePackages: ["ArdiaRuntime"],
    checksCore: true,
    checksIdentity: true,
    stagesContentRules: true,
    settings: {
      ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES: "AppIcon-midnight AppIcon-daylight AppIcon-plum AppIcon-ocean AppIcon-mono AppIcon-noir AppIcon-default-flat AppIcon-midnight-flat AppIcon-daylight-flat AppIcon-plum-flat AppIcon-ocean-flat AppIcon-mono-flat AppIcon-noir-flat AppIcon-tinted-plum AppIcon-tinted-plum-dark AppIcon-tinted-blue AppIcon-tinted-blue-dark AppIcon-tinted-purple AppIcon-tinted-purple-dark AppIcon-tinted-pink AppIcon-tinted-pink-dark AppIcon-tinted-red AppIcon-tinted-red-dark AppIcon-tinted-orange AppIcon-tinted-orange-dark AppIcon-tinted-yellow AppIcon-tinted-yellow-dark AppIcon-tinted-green AppIcon-tinted-green-dark",
      ASSETCATALOG_COMPILER_APPICON_NAME: "AppIcon",
      ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME: "AccentColor",
      CODE_SIGN_ENTITLEMENTS: "Config/Ardia$(ARDIA_ENTITLEMENTS_$(ARDIA_DEFAULT_BROWSER)).entitlements",
      ENABLE_PREVIEWS: "YES",
      ENABLE_USER_SCRIPT_SANDBOXING: "NO",
      GENERATE_INFOPLIST_FILE: "NO",
      INFOPLIST_FILE: "Config/Ardia-Info.plist",
      LD_RUNPATH_SEARCH_PATHS: "$(inherited) @executable_path/Frameworks",
      PRODUCT_BUNDLE_IDENTIFIER: "$(ARDIA_BUNDLE_ROOT)",
    },
  },
  {
    name: "ArdiaShare",
    folder: "Extensions/Share",
    product: "ArdiaShare.appex",
    fileType: "wrapper.app-extension",
    productType: "com.apple.product-type.app-extension",
    packages: ["ArdiaDesign", "ArdiaSystem"],
    corePackages: ["ArdiaCoreKit"],
    settings: {
      ...extensionSettings,
      CODE_SIGN_ENTITLEMENTS: "Config/Share.entitlements",
      INFOPLIST_FILE: "Config/Share-Info.plist",
      INFOPLIST_KEY_CFBundleDisplayName: "$(ARDIA_DISPLAY_NAME)",
      PRODUCT_BUNDLE_IDENTIFIER: "$(ARDIA_BUNDLE_ROOT).share",
    },
  },
  {
    name: "ArdiaOpen",
    folder: "Extensions/Action",
    product: "ArdiaOpen.appex",
    fileType: "wrapper.app-extension",
    productType: "com.apple.product-type.app-extension",
    packages: ["ArdiaDesign", "ArdiaSystem"],
    corePackages: ["ArdiaCoreKit"],
    settings: {
      ...extensionSettings,
      CODE_SIGN_ENTITLEMENTS: "Config/Open.entitlements",
      INFOPLIST_FILE: "Config/Open-Info.plist",
      INFOPLIST_KEY_CFBundleDisplayName: "Open in $(ARDIA_DISPLAY_NAME)",
      PRODUCT_BUNDLE_IDENTIFIER: "$(ARDIA_BUNDLE_ROOT).open",
    },
  },
  {
    name: "ArdiaWidgets",
    folder: "Extensions/Widgets",
    product: "ArdiaWidgets.appex",
    fileType: "wrapper.app-extension",
    productType: "com.apple.product-type.app-extension",
    packages: ["ArdiaDesign", "ArdiaSystem"],
    settings: {
      ...extensionSettings,
      CODE_SIGN_ENTITLEMENTS: "Config/Widgets.entitlements",
      INFOPLIST_FILE: "Config/Widgets-Info.plist",
      INFOPLIST_KEY_CFBundleDisplayName: "$(ARDIA_DISPLAY_NAME)",
      PRODUCT_BUNDLE_IDENTIFIER: "$(ARDIA_BUNDLE_ROOT).widgets",
    },
  },
];

const identitySettings = Object.fromEntries(
  Object.entries(IDENTITIES).flatMap(([name, identity]) => [
    [`ARDIA_APP_GROUP_${name}`, identity.appGroup],
    [`ARDIA_BUNDLE_ROOT_${name}`, identity.bundleRoot],
    [`ARDIA_DISPLAY_NAME_${name}`, identity.displayName],
    [`ARDIA_URL_SCHEME_${name}`, identity.urlScheme],
  ]),
);

const projectSettings = {
  ...identitySettings,
  ALWAYS_SEARCH_USER_PATHS: "NO",
  ARDIA_APP_GROUP: "$(ARDIA_APP_GROUP_$(ARDIA_IDENTITY))",
  ARDIA_BUNDLE_ROOT: "$(ARDIA_BUNDLE_ROOT_$(ARDIA_IDENTITY))",
  ARDIA_BUILD_COMMIT: "",
  ARDIA_BUILD_DIRTY: "",
  ARDIA_BUILD_SOURCE: "",
  ARDIA_DEFAULT_BROWSER: "YES",
  ARDIA_ENTITLEMENTS_NO: "",
  ARDIA_DISPLAY_NAME: "$(ARDIA_DISPLAY_NAME_$(ARDIA_IDENTITY))",
  ARDIA_ENTITLEMENTS_YES: "-DefaultBrowser",
  ARDIA_IDENTITY: DEFAULT_IDENTITY,
  ARDIA_RELEASE_VERSION: "",
  ARDIA_URL_SCHEME: "$(ARDIA_URL_SCHEME_$(ARDIA_IDENTITY))",
  ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS: "YES",
  CLANG_ENABLE_MODULES: "YES",
  CLANG_ENABLE_OBJC_ARC: "YES",
  CODE_SIGN_STYLE: "Automatic",
  CURRENT_PROJECT_VERSION: "1",
  DEVELOPMENT_TEAM: TEAM,
  ENABLE_STRICT_OBJC_MSGSEND: "YES",
  ENABLE_USER_SCRIPT_SANDBOXING: "YES",
  GCC_TREAT_WARNINGS_AS_ERRORS: "YES",
  IPHONEOS_DEPLOYMENT_TARGET: DEPLOYMENT,
  LOCALIZATION_PREFERS_STRING_CATALOGS: "YES",
  MARKETING_VERSION: "0.1.0",
  PRODUCT_NAME: "$(TARGET_NAME)",
  SDKROOT: "iphoneos",
  STRING_CATALOG_GENERATE_SYMBOLS: "YES",
  SUPPORTED_PLATFORMS: "iphoneos iphonesimulator",
  SUPPORTS_MACCATALYST: "NO",
  SUPPORTS_MAC_DESIGNED_FOR_IPHONE_IPAD: "NO",
  SUPPORTS_XR_DESIGNED_FOR_IPHONE_IPAD: "NO",
  SWIFT_APPROACHABLE_CONCURRENCY: "YES",
  SWIFT_DEFAULT_ACTOR_ISOLATION: "MainActor",
  SWIFT_EMIT_LOC_STRINGS: "YES",
  SWIFT_STRICT_CONCURRENCY: "complete",
  SWIFT_TREAT_WARNINGS_AS_ERRORS: "YES",
  SWIFT_UPCOMING_FEATURE_EXISTENTIAL_ANY: "YES",
  SWIFT_UPCOMING_FEATURE_MEMBER_IMPORT_VISIBILITY: "YES",
  SWIFT_VERSION: "6.0",
  TARGETED_DEVICE_FAMILY: "1",
};

const configurationSettings = {
  Debug: {
    ARDIA_TEST_BUILD: "YES",
    COPY_PHASE_STRIP: "NO",
    STRIP_INSTALLED_PRODUCT: "NO",
    DEBUG_INFORMATION_FORMAT: "dwarf",
    ENABLE_TESTABILITY: "YES",
    GCC_OPTIMIZATION_LEVEL: "0",
    ONLY_ACTIVE_ARCH: "YES",
    SWIFT_ACTIVE_COMPILATION_CONDITIONS: "DEBUG $(inherited)",
    SWIFT_OPTIMIZATION_LEVEL: "-Onone",
  },
  Release: {
    ARDIA_TEST_BUILD: "NO",
    DEBUG_INFORMATION_FORMAT: "dwarf-with-dsym",
    ENABLE_NS_ASSERTIONS: "NO",
    SWIFT_COMPILATION_MODE: "wholemodule",
    VALIDATE_PRODUCT: "YES",
  },
};

const quote = (value) => (/^[A-Za-z0-9_./$]+$/.test(value) && !value.includes("$(") ? value : `"${value.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"`);

const dict = (entries, indent) => {
  const pad = "\t".repeat(indent);
  return `{\n${Object.keys(entries)
    .sort()
    .map((key) => `${pad}\t${quote(key)} = ${quote(entries[key])};`)
    .join("\n")}\n${pad}}`;
};

const pbxText = (text) => text.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("\n", "\\n");

const identityCheck = [
  'case "$ARDIA_IDENTITY" in',
  ...Object.entries(IDENTITIES).map(([name, identity]) => `  ${name}) expected="${identity.bundleRoot} ${identity.appGroup} ${identity.urlScheme}" ;;`),
  `  *) echo "error: ARDIA_IDENTITY must be one of ${Object.keys(IDENTITIES).join(", ")}, not '$ARDIA_IDENTITY'"; exit 1 ;;`,
  "esac",
  'if [ "$PRODUCT_BUNDLE_IDENTIFIER $ARDIA_APP_GROUP $ARDIA_URL_SCHEME" != "$expected" ]; then',
  '  echo "error: $ARDIA_IDENTITY builds must use $expected, got $PRODUCT_BUNDLE_IDENTIFIER $ARDIA_APP_GROUP $ARDIA_URL_SCHEME"',
  "  exit 1",
  "fi",
  'if [ "$ARDIA_IDENTITY" = replacement ]; then',
  '  echo "warning: in-place replacement build for $PRODUCT_BUNDLE_IDENTIFIER; installing it replaces the Expo app and imports its data"',
  "fi",
  "",
].join("\n");

const list = (ids) => `(\n${ids.map((value) => `\t\t\t\t${value},`).join("\n")}\n\t\t\t)`;

const contentRulesStage = [
  'dest="$TARGET_BUILD_DIR/$UNLOCALIZED_RESOURCES_FOLDER_PATH/ContentRules"',
  'if [ "$CONFIGURATION" = Release ]; then',
  '  exec "$SRCROOT/scripts/stage-content-rules" "$dest"',
  "fi",
  'exec "$SRCROOT/scripts/stage-content-rules" --optional "$dest"',
  "",
].join("\n");

const PROJECT_ID = id("project");
const MAIN_GROUP = id("group", "main");
const PRODUCTS_GROUP = id("group", "products");
const PACKAGE_REF = id("package", "ArdiaUI");
const CORE_PACKAGE_REF = id("package", "ArdiaMobileCore");
const RUNTIME_PACKAGE_REF = id("package", "ArdiaRuntime");
const SITE_ICONS_REF = id("folder", "site-icons");
const SITE_ICONS_BUILD_FILE = id("buildfile", "Ardia", "site-icons");
const sections = new Map();
const add = (isa, objectId, body) => {
  if (!sections.has(isa)) sections.set(isa, []);
  sections.get(isa).push(`\t\t${objectId} = {isa = ${isa}; ${body}};`);
};
const addBlock = (isa, objectId, lines) => {
  if (!sections.has(isa)) sections.set(isa, []);
  sections.get(isa).push(`\t\t${objectId} = {\n\t\t\tisa = ${isa};\n${lines.map((line) => `\t\t\t${line}`).join("\n")}\n\t\t};`);
};

const configurationList = (owner, settingsFor) => {
  const listId = id("configlist", owner);
  const configIds = ["Debug", "Release"].map((name) => {
    const configId = id("config", owner, name);
    addBlock("XCBuildConfiguration", configId, [`buildSettings = ${dict(settingsFor(name), 3)};`, `name = ${name};`]);
    return configId;
  });
  addBlock("XCConfigurationList", listId, [`buildConfigurations = ${list(configIds)};`, "defaultConfigurationIsVisible = 0;", "defaultConfigurationName = Release;"]);
  return listId;
};

const extensionNames = targets.filter((target) => target.productType.endsWith("app-extension")).map((target) => target.name);

for (const target of targets) {
  target.id = id("target", target.name);
  target.productRef = id("product", target.name);
  target.group = id("syncgroup", target.folder);
  add("PBXFileReference", target.productRef, `explicitFileType = ${quote(target.fileType)}; includeInIndex = 0; path = ${quote(target.product)}; sourceTree = BUILT_PRODUCTS_DIR; `);
  add("PBXFileSystemSynchronizedRootGroup", target.group, `path = ${quote(target.folder)}; sourceTree = "<group>"; `);
}

for (const target of targets) {
  const products = [...target.packages.map((name) => [PACKAGE_REF, name]), ...(target.corePackages ?? []).map((name) => [CORE_PACKAGE_REF, name]), ...(target.runtimePackages ?? []).map((name) => [RUNTIME_PACKAGE_REF, name])];
  const frameworkFiles = products.map(([packageRef, name]) => {
    const dependency = id("packagedep", target.name, name);
    const buildFile = id("buildfile", target.name, name);
    add("XCSwiftPackageProductDependency", dependency, `package = ${packageRef}; productName = ${name}; `);
    add("PBXBuildFile", buildFile, `productRef = ${dependency}; `);
    return { dependency, buildFile };
  });
  const sources = id("phase", target.name, "sources");
  const frameworks = id("phase", target.name, "frameworks");
  const resources = id("phase", target.name, "resources");
  add("PBXSourcesBuildPhase", sources, "buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; ");
  add("PBXFrameworksBuildPhase", frameworks, `buildActionMask = 2147483647; files = (${frameworkFiles.map((file) => `${file.buildFile}, `).join("")}); runOnlyForDeploymentPostprocessing = 0; `);
  const resourceFiles = target.name === "Ardia" ? [SITE_ICONS_BUILD_FILE] : [];
  add("PBXResourcesBuildPhase", resources, `buildActionMask = 2147483647; files = (${resourceFiles.map((file) => `${file}, `).join("")}); runOnlyForDeploymentPostprocessing = 0; `);
  const phases = [sources, frameworks, resources];
  if (target.checksCore) {
    const check = id("phase", target.name, "check-core");
    const script = 'if [ \\"${ARDIA_BUILD_CORE:-0}\\" = 1 ]; then exec \\"$SRCROOT/../../scripts/mobile/build-core.sh\\"; fi\\nexec \\"$SRCROOT/../../scripts/mobile/build-core.sh\\" --check\\n';
    add("PBXShellScriptBuildPhase", check, `alwaysOutOfDate = 1; buildActionMask = 2147483647; files = (); inputFileListPaths = (); inputPaths = (); name = "Check Mobile Core"; outputFileListPaths = (); outputPaths = (); runOnlyForDeploymentPostprocessing = 0; shellPath = /bin/sh; shellScript = "${script}"; showEnvVarsInLog = 0; `);
    phases.unshift(check);
  }
  if (target.checksIdentity) {
    const check = id("phase", target.name, "check-identity");
    add("PBXShellScriptBuildPhase", check, `alwaysOutOfDate = 1; buildActionMask = 2147483647; files = (); inputFileListPaths = (); inputPaths = (); name = "Check App Identity"; outputFileListPaths = (); outputPaths = (); runOnlyForDeploymentPostprocessing = 0; shellPath = /bin/sh; shellScript = "${pbxText(identityCheck)}"; showEnvVarsInLog = 0; `);
    phases.unshift(check);
  }
  if (target.stagesContentRules) {
    const stage = id("phase", target.name, "stage-content-rules");
    add("PBXShellScriptBuildPhase", stage, `alwaysOutOfDate = 1; buildActionMask = 2147483647; files = (); inputFileListPaths = (); inputPaths = (); name = "Stage Content Rules"; outputFileListPaths = (); outputPaths = (); runOnlyForDeploymentPostprocessing = 0; shellPath = /bin/sh; shellScript = "${pbxText(contentRulesStage)}"; showEnvVarsInLog = 0; `);
    phases.push(stage);
  }
  const dependencies = [];
  if (target.name === "Ardia") {
    const embed = id("phase", "Ardia", "embed");
    const embedded = extensionNames.map((name) => {
      const extension = targets.find((candidate) => candidate.name === name);
      const buildFile = id("embed", name);
      add("PBXBuildFile", buildFile, `fileRef = ${extension.productRef}; settings = {ATTRIBUTES = (RemoveHeadersOnCopy, ); }; `);
      const proxy = id("proxy", name);
      add("PBXContainerItemProxy", proxy, `containerPortal = ${PROJECT_ID}; proxyType = 1; remoteGlobalIDString = ${extension.id}; remoteInfo = ${name}; `);
      const dependency = id("dependency", name);
      add("PBXTargetDependency", dependency, `target = ${extension.id}; targetProxy = ${proxy}; `);
      dependencies.push(dependency);
      return buildFile;
    });
    add("PBXCopyFilesBuildPhase", embed, `buildActionMask = 2147483647; dstPath = ""; dstSubfolderSpec = 13; files = (${embedded.map((file) => `${file}, `).join("")}); name = "Embed Foundation Extensions"; runOnlyForDeploymentPostprocessing = 0; `);
    phases.push(embed);
  }
  const configList = configurationList(target.name, () => target.settings);
  addBlock("PBXNativeTarget", target.id, [
    `buildConfigurationList = ${configList};`,
    `buildPhases = ${list(phases)};`,
    "buildRules = (\n\t\t\t);",
    `dependencies = ${list(dependencies)};`,
    `fileSystemSynchronizedGroups = ${list([target.group])};`,
    `name = ${target.name};`,
    `packageProductDependencies = ${list(frameworkFiles.map((file) => file.dependency))};`,
    `productName = ${target.name};`,
    `productReference = ${target.productRef};`,
    `productType = ${quote(target.productType)};`,
  ]);
}

const configGroup = id("syncgroup", "Config");
add("PBXFileSystemSynchronizedRootGroup", configGroup, 'path = Config; sourceTree = "<group>"; ');
const scriptsGroup = id("syncgroup", "scripts");
add("PBXFileSystemSynchronizedRootGroup", scriptsGroup, 'path = scripts; sourceTree = "<group>"; ');
add("PBXFileReference", SITE_ICONS_REF, 'lastKnownFileType = folder; name = "site-icons"; path = "../../crates/ardia-ui/assets/site-icons"; sourceTree = SOURCE_ROOT; ');
add("PBXBuildFile", SITE_ICONS_BUILD_FILE, `fileRef = ${SITE_ICONS_REF}; `);
add("PBXGroup", PRODUCTS_GROUP, `children = (${targets.map((target) => `${target.productRef}, `).join("")}); name = Products; sourceTree = "<group>"; `);
add("PBXGroup", MAIN_GROUP, `children = (${[...targets.map((target) => target.group), configGroup, scriptsGroup, SITE_ICONS_REF, PRODUCTS_GROUP].map((value) => `${value}, `).join("")}); sourceTree = "<group>"; `);
add("XCLocalSwiftPackageReference", PACKAGE_REF, "relativePath = ArdiaUI; ");
add("XCLocalSwiftPackageReference", CORE_PACKAGE_REF, "relativePath = ../../packages/mobile-core; ");
add("XCLocalSwiftPackageReference", RUNTIME_PACKAGE_REF, "relativePath = ArdiaRuntime; ");

const projectConfigList = configurationList("project", (name) => ({ ...projectSettings, ...configurationSettings[name] }));
addBlock("PBXProject", PROJECT_ID, [
  `attributes = {\n\t\t\t\tBuildIndependentTargetsInParallel = 1;\n\t\t\t\tLastSwiftUpdateCheck = ${TOOLS};\n\t\t\t\tLastUpgradeCheck = ${TOOLS};\n\t\t\t\tTargetAttributes = {\n${targets.map((target) => `\t\t\t\t\t${target.id} = {\n\t\t\t\t\t\tCreatedOnToolsVersion = 27.2;\n\t\t\t\t\t};`).join("\n")}\n\t\t\t\t};\n\t\t\t};`,
  `buildConfigurationList = ${projectConfigList};`,
  "developmentRegion = en;",
  "hasScannedForEncodings = 0;",
  "knownRegions = (\n\t\t\t\ten,\n\t\t\t\tBase,\n\t\t\t);",
  `mainGroup = ${MAIN_GROUP};`,
  "minimizedProjectReferenceProxies = 1;",
  `packageReferences = ${list([PACKAGE_REF, CORE_PACKAGE_REF, RUNTIME_PACKAGE_REF])};`,
  "preferredProjectObjectVersion = 77;",
  `productRefGroup = ${PRODUCTS_GROUP};`,
  'projectDirPath = "";',
  'projectRoot = "";',
  `targets = ${list(targets.map((target) => target.id))};`,
]);

const body = [...sections.keys()]
  .sort()
  .map((isa) => `\n/* Begin ${isa} section */\n${sections.get(isa).sort().join("\n")}\n/* End ${isa} section */\n`)
  .join("");
const pbxproj = `// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tclasses = {\n\t};\n\tobjectVersion = 77;\n\tobjects = {\n${body}\t};\n\trootObject = ${PROJECT_ID};\n}\n`;

const buildable = (target) =>
  `<BuildableReference BuildableIdentifier = "primary" BlueprintIdentifier = "${target.id}" BuildableName = "${target.product}" BlueprintName = "${target.name}" ReferencedContainer = "container:Ardia.xcodeproj"></BuildableReference>`;

const app = targets[0];
const scheme = (target) => {
  const built = target === app ? [app] : [target, app];
  const entries = built
    .map((entry) => `      <BuildActionEntry buildForTesting = "YES" buildForRunning = "YES" buildForProfiling = "YES" buildForArchiving = "YES" buildForAnalyzing = "YES">\n        ${buildable(entry)}\n      </BuildActionEntry>`)
    .join("\n");
  const testPlan = target === app ? `\n    <TestPlans>\n      <TestPlanReference reference = "container:Ardia.xctestplan" default = "YES"></TestPlanReference>\n    </TestPlans>` : "";
  return `<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion = "${TOOLS}" version = "1.7">
  <BuildAction parallelizeBuildables = "YES" buildImplicitDependencies = "YES">
    <BuildActionEntries>
${entries}
    </BuildActionEntries>
  </BuildAction>
  <TestAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" shouldUseLaunchSchemeArgsEnv = "YES">${testPlan}
  </TestAction>
  <LaunchAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle = "0" useCustomWorkingDirectory = "NO" ignoresPersistentStateOnLaunch = "NO" debugDocumentVersioning = "YES" debugServiceExtension = "internal" allowLocationSimulation = "YES">
    <BuildableProductRunnable runnableDebuggingMode = "0">
      ${buildable(app)}
    </BuildableProductRunnable>
  </LaunchAction>
  <ProfileAction buildConfiguration = "Release" shouldUseLaunchSchemeArgsEnv = "YES" savedToolIdentifier = "" useCustomWorkingDirectory = "NO" debugDocumentVersioning = "YES">
    <BuildableProductRunnable runnableDebuggingMode = "0">
      ${buildable(app)}
    </BuildableProductRunnable>
  </ProfileAction>
  <AnalyzeAction buildConfiguration = "Debug"></AnalyzeAction>
  <ArchiveAction buildConfiguration = "Release" revealArchiveInOrganizer = "YES"></ArchiveAction>
</Scheme>
`;
};

const testPlan = {
  configurations: [{ id: "6A1B2C3D-0000-4000-8000-000000000001", name: "Default", options: {} }],
  defaultOptions: { testExecutionOrdering: "random" },
  testTargets: TEST_TARGETS.map((name) => ({ parallelizable: true, target: { containerPath: "container:ArdiaUI", identifier: name, name } })),
  version: 1,
};

const swiftIdentities = readFileSync(join(ROOT, "ArdiaUI", "Sources", "ArdiaDesign", "Identity", "AppIdentity.swift"), "utf8");
const swiftKinds = Object.fromEntries([...swiftIdentities.matchAll(/^\s+case (\w+)(?: = "([\w-]+)")?$/gm)].map(([, name, raw]) => [name, raw ?? name]));
const identityDrift = Object.entries(IDENTITIES).filter(([name, identity]) => {
  const kind = Object.keys(swiftKinds).find((key) => swiftKinds[key] === name);
  const declared = kind && swiftIdentities.match(new RegExp(`kind: \\.${kind}, bundleRoot: "([^"]+)", appGroup: "([^"]+)", urlScheme: "([^"]+)"`));
  return !declared || declared[1] !== identity.bundleRoot || declared[2] !== identity.appGroup || declared[3] !== identity.urlScheme;
});
if (identityDrift.length || Object.keys(swiftKinds).length !== Object.keys(IDENTITIES).length) {
  console.error(`AppIdentity.swift and IDENTITIES disagree: ${identityDrift.map(([name]) => name).join(", ") || "different kinds"}`);
  process.exit(1);
}

const outputs = new Map([
  [join(PROJECT, "project.pbxproj"), pbxproj],
  ...targets.map((target) => [join(PROJECT, "xcshareddata", "xcschemes", `${target.name}.xcscheme`), scheme(target)]),
  [join(ROOT, "Ardia.xctestplan"), `${JSON.stringify(testPlan, null, 2)}\n`],
]);

const readOrNull = (path) => {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return null;
  }
};

if (process.argv.includes("--check")) {
  const stale = [...outputs].filter(([path, content]) => readOrNull(path) !== content).map(([path]) => path);
  if (stale.length) {
    console.error(`stale generated files, run node apps/iphone/scripts/generate-project.mjs:\n${stale.join("\n")}`);
    process.exit(1);
  }
  console.log(`${PROJECT} matches the generator`);
} else {
  mkdirSync(join(PROJECT, "xcshareddata", "xcschemes"), { recursive: true });
  for (const [path, content] of outputs) writeFileSync(path, content);
  console.log(`wrote ${PROJECT} with ${targets.length} targets`);
}
