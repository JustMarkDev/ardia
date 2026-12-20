use super::commands::{CommandSpec, FieldType, HostModuleId, ParamSpec};
use super::scopes::{PermissionScope, PluginCapability};

const fn req(name: &'static str, field_type: FieldType, description: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        field_type,
        required: true,
        description,
    }
}

const fn opt(name: &'static str, field_type: FieldType, description: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        field_type,
        required: false,
        description,
    }
}

const fn portable(
    id: &'static str,
    module: HostModuleId,
    summary: &'static str,
    scope: PermissionScope,
    required_capabilities: &'static [PluginCapability],
    params: &'static [ParamSpec],
) -> CommandSpec {
    CommandSpec {
        id,
        module,
        summary,
        scope,
        required_capabilities,
        desktop_only: false,
        params,
    }
}

const fn desktop_only(
    id: &'static str,
    module: HostModuleId,
    summary: &'static str,
    scope: PermissionScope,
    required_capabilities: &'static [PluginCapability],
    params: &'static [ParamSpec],
) -> CommandSpec {
    CommandSpec {
        id,
        module,
        summary,
        scope,
        required_capabilities,
        desktop_only: true,
        params,
    }
}

pub const COMMANDS: &[CommandSpec] = &[
    portable(
        "tabs.list",
        HostModuleId::Tabs,
        "List open tabs in the active scope",
        PermissionScope::TabsRead,
        &[PluginCapability::Tabs],
        &[],
    ),
    portable(
        "tabs.active",
        HostModuleId::Tabs,
        "Read metadata for the active tab",
        PermissionScope::TabsRead,
        &[PluginCapability::Tabs],
        &[],
    ),
    portable(
        "tabs.open",
        HostModuleId::Tabs,
        "Open a new tab at a URL",
        PermissionScope::TabsWrite,
        &[PluginCapability::Tabs],
        &[
            req("url", FieldType::String, "Destination URL to open"),
            opt(
                "active",
                FieldType::Boolean,
                "Whether to activate the newly opened tab",
            ),
        ],
    ),
    portable(
        "tabs.activate",
        HostModuleId::Tabs,
        "Switch focus to a tab by ID",
        PermissionScope::TabsWrite,
        &[PluginCapability::Tabs],
        &[req(
            "tabId",
            FieldType::String,
            "Identifier of the tab to activate",
        )],
    ),
    portable(
        "tabs.close",
        HostModuleId::Tabs,
        "Close a tab by ID",
        PermissionScope::TabsWrite,
        &[PluginCapability::Tabs],
        &[req(
            "tabId",
            FieldType::String,
            "Identifier of the tab to close",
        )],
    ),
    portable(
        "tabs.navigate",
        HostModuleId::Tabs,
        "Navigate an existing tab to a new URL",
        PermissionScope::TabsWrite,
        &[PluginCapability::Tabs],
        &[
            req(
                "tabId",
                FieldType::String,
                "Identifier of the tab to navigate",
            ),
            req("url", FieldType::String, "Destination URL"),
        ],
    ),
    portable(
        "bookmarks.search",
        HostModuleId::Browser,
        "Search saved bookmarks",
        PermissionScope::BookmarksRead,
        &[PluginCapability::Browser],
        &[
            req("query", FieldType::String, "Search query text"),
            opt(
                "limit",
                FieldType::Integer,
                "Maximum number of bookmark results",
            ),
        ],
    ),
    portable(
        "history.search",
        HostModuleId::Browser,
        "Search browsing history entries",
        PermissionScope::HistoryRead,
        &[PluginCapability::Browser],
        &[
            req("query", FieldType::String, "Search query text"),
            opt(
                "limit",
                FieldType::Integer,
                "Maximum number of history results",
            ),
        ],
    ),
    portable(
        "spaces.list",
        HostModuleId::State,
        "List configured spaces and profiles",
        PermissionScope::SpacesRead,
        &[PluginCapability::State],
        &[],
    ),
    portable(
        "state.snapshot",
        HostModuleId::State,
        "Read a structured snapshot of browser state",
        PermissionScope::BrowserStateRead,
        &[PluginCapability::State],
        &[opt(
            "include",
            FieldType::StringArray,
            "Optional list of state slices to include",
        )],
    ),
    portable(
        "storage.get",
        HostModuleId::Storage,
        "Read a value from plugin key-value storage",
        PermissionScope::Storage,
        &[PluginCapability::Storage],
        &[
            req("key", FieldType::String, "Storage entry key"),
            opt("scope", FieldType::String, "Optional profile scope"),
        ],
    ),
    portable(
        "storage.set",
        HostModuleId::Storage,
        "Write a value to plugin key-value storage",
        PermissionScope::Storage,
        &[PluginCapability::Storage],
        &[
            req("key", FieldType::String, "Storage entry key"),
            req("value", FieldType::String, "Serialized value to store"),
            opt("scope", FieldType::String, "Optional profile scope"),
        ],
    ),
    portable(
        "storage.remove",
        HostModuleId::Storage,
        "Remove a value from plugin key-value storage",
        PermissionScope::Storage,
        &[PluginCapability::Storage],
        &[
            req("key", FieldType::String, "Storage entry key"),
            opt("scope", FieldType::String, "Optional profile scope"),
        ],
    ),
    portable(
        "storage.keys",
        HostModuleId::Storage,
        "List keys stored in plugin key-value storage",
        PermissionScope::Storage,
        &[PluginCapability::Storage],
        &[opt("scope", FieldType::String, "Optional profile scope")],
    ),
    portable(
        "secrets.get",
        HostModuleId::Secrets,
        "Read a secret from the plugin keychain namespace",
        PermissionScope::Secrets,
        &[PluginCapability::Secrets],
        &[req("key", FieldType::String, "Secret entry key")],
    ),
    portable(
        "secrets.set",
        HostModuleId::Secrets,
        "Store a secret in the plugin keychain namespace",
        PermissionScope::Secrets,
        &[PluginCapability::Secrets],
        &[
            req("key", FieldType::String, "Secret entry key"),
            req("value", FieldType::String, "Secret payload value"),
        ],
    ),
    portable(
        "secrets.remove",
        HostModuleId::Secrets,
        "Delete a secret from the plugin keychain namespace",
        PermissionScope::Secrets,
        &[PluginCapability::Secrets],
        &[req("key", FieldType::String, "Secret entry key")],
    ),
    portable(
        "clipboard.readText",
        HostModuleId::Clipboard,
        "Read plain text from the clipboard",
        PermissionScope::Clipboard,
        &[PluginCapability::Clipboard],
        &[],
    ),
    portable(
        "clipboard.writeText",
        HostModuleId::Clipboard,
        "Write plain text to the clipboard",
        PermissionScope::Clipboard,
        &[PluginCapability::Clipboard],
        &[req("text", FieldType::String, "Text content to copy")],
    ),
    portable(
        "net.fetch",
        HostModuleId::Net,
        "Perform an HTTP or HTTPS request",
        PermissionScope::Network,
        &[PluginCapability::Net],
        &[
            req("url", FieldType::String, "Request URL"),
            opt("method", FieldType::String, "HTTP method name"),
            opt("headers", FieldType::Object, "Optional request headers map"),
        ],
    ),
    portable(
        "chrome.slots",
        HostModuleId::Chrome,
        "Discover available browser chrome slots",
        PermissionScope::Chrome,
        &[PluginCapability::Chrome],
        &[],
    ),
    portable(
        "chrome.notify",
        HostModuleId::Chrome,
        "Display a non-blocking plugin notification",
        PermissionScope::Chrome,
        &[PluginCapability::Chrome],
        &[
            req("title", FieldType::String, "Notification heading text"),
            opt(
                "body",
                FieldType::String,
                "Optional notification detail text",
            ),
        ],
    ),
    desktop_only(
        "windows.list",
        HostModuleId::Browser,
        "List open browser windows",
        PermissionScope::WindowManagement,
        &[PluginCapability::Browser],
        &[],
    ),
    desktop_only(
        "windows.focus",
        HostModuleId::Browser,
        "Focus a browser window by ID",
        PermissionScope::WindowManagement,
        &[PluginCapability::Browser],
        &[req(
            "windowId",
            FieldType::String,
            "Identifier of the window to focus",
        )],
    ),
    desktop_only(
        "tabs.layout",
        HostModuleId::Tabs,
        "Read a window tab layout snapshot for save and restore",
        PermissionScope::TabsLayout,
        &[PluginCapability::Tabs],
        &[
            opt("windowId", FieldType::String, "Optional target window ID"),
            opt("profile", FieldType::String, "Optional profile ID"),
        ],
    ),
    desktop_only(
        "cdp.attach",
        HostModuleId::Cdp,
        "Attach a Chrome DevTools Protocol session to a tab",
        PermissionScope::DevTools,
        &[PluginCapability::Cdp],
        &[req(
            "tabId",
            FieldType::String,
            "Identifier of the target tab",
        )],
    ),
    desktop_only(
        "cdp.send",
        HostModuleId::Cdp,
        "Send a DevTools protocol command to an attached tab",
        PermissionScope::DevTools,
        &[PluginCapability::Cdp],
        &[
            req("tabId", FieldType::String, "Identifier of the attached tab"),
            req("method", FieldType::String, "CDP method name"),
            opt(
                "params",
                FieldType::Object,
                "Optional CDP method parameters",
            ),
        ],
    ),
    desktop_only(
        "cdp.detach",
        HostModuleId::Cdp,
        "Detach a Chrome DevTools Protocol session from a tab",
        PermissionScope::DevTools,
        &[PluginCapability::Cdp],
        &[req(
            "tabId",
            FieldType::String,
            "Identifier of the attached tab",
        )],
    ),
    desktop_only(
        "process.spawn",
        HostModuleId::Process,
        "Spawn a managed local subprocess",
        PermissionScope::Subprocess,
        &[PluginCapability::Process],
        &[
            req("command", FieldType::String, "Executable name or path"),
            opt("args", FieldType::StringArray, "Optional argument list"),
        ],
    ),
    desktop_only(
        "process.kill",
        HostModuleId::Process,
        "Terminate a managed local subprocess",
        PermissionScope::Subprocess,
        &[PluginCapability::Process],
        &[req(
            "pid",
            FieldType::Integer,
            "Process identifier to terminate",
        )],
    ),
    desktop_only(
        "fs.readText",
        HostModuleId::Fs,
        "Read a UTF-8 text file from disk",
        PermissionScope::FileSystem,
        &[PluginCapability::Fs],
        &[req("path", FieldType::String, "File path to read")],
    ),
    desktop_only(
        "fs.writeText",
        HostModuleId::Fs,
        "Write UTF-8 text content to disk",
        PermissionScope::FileSystem,
        &[PluginCapability::Fs],
        &[
            req("path", FieldType::String, "Destination file path"),
            req("text", FieldType::String, "UTF-8 text payload to write"),
        ],
    ),
    desktop_only(
        "engine.call",
        HostModuleId::Engine,
        "Invoke an allow-listed browser engine service",
        PermissionScope::EngineServices,
        &[PluginCapability::Engine],
        &[
            req("service", FieldType::String, "Engine service identifier"),
            opt(
                "args",
                FieldType::Object,
                "Optional service argument object",
            ),
        ],
    ),
    desktop_only(
        "engine.profiles",
        HostModuleId::Engine,
        "List active browser engine profiles",
        PermissionScope::EngineServices,
        &[PluginCapability::Engine],
        &[],
    ),
];
