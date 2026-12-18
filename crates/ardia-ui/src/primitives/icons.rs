mod element;

use crate::icon_picker::symbols::SymbolWeight;
pub use crate::primitives::symbol_glyphs::symbol_fit;
use crate::primitives::symbol_glyphs::{
    InkGained, SymbolGlyph, SymbolMask, SymbolRaster, cached_symbol_mask, fitted_symbol_glyph,
    glyph_bounds, ink_gained_for, symbol_name as drawn_symbol_name,
};
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use ardia_theme::tokens::system::SYMBOL_MASK;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{Bounds, ContentMask, Hsla, Pixels, SharedString, TransformationMatrix, Window};

use crate::primitives::icon_glyphs::{glyph, icons};

icons! {
    SidebarLeft => "sidebar.left", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2.5\"/><path d=\"M6 2.75v10.5M3.6 5.4h.9M3.6 7.4h.9\"/>";
    ChevronLeft => "chevron.left", "<path d=\"M10 2.75 4.75 8 10 13.25\"/>";
    ChevronRight => "chevron.right", "<path d=\"M6 2.75 11.25 8 6 13.25\"/>";
    ChevronRightDouble => "chevron.right.2", "<path d=\"M2.5 2.75 7.75 8 2.5 13.25M8.25 2.75 13.5 8 8.25 13.25\"/>";
    ChevronDown => "chevron.down", "<path d=\"M3.25 5.75 8 10.5l4.75-4.75\"/>";
    ChevronUp => "chevron.up", "<path d=\"M3.25 10.25 8 5.5l4.75 4.75\"/>";
    Reload => "arrow.clockwise", "<path d=\"M13.5 8A5.5 5.5 0 1 1 8 2.5c1.54 0 3.02.62 4.12 1.68l1.38 1.32\"/><path d=\"M13.5 2.25V5.5h-3.25\"/>";
    XMark => "xmark", "<path d=\"M4 4l8 8M12 4l-8 8\"/>";
    Plus => "plus", "<path d=\"M8 3v10M3 8h10\"/>";
    Minus => "minus", "<path d=\"M3 8h10\"/>";
    ArrowDownCircle => "arrow.down.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M8 4.75v6.25M5.5 8.5 8 11l2.5-2.5\"/>";
    Lock => "lock", "<rect x=\"3.25\" y=\"7\" width=\"9.5\" height=\"7\" rx=\"1.75\"/><path d=\"M5.25 7V5a2.75 2.75 0 0 1 5.5 0v2\"/>";
    Shield => "shield", "<path d=\"M8 1.75 13 3.75v3.9c0 3.15-2.1 5.6-5 6.6-2.9-1-5-3.45-5-6.6v-3.9Z\"/>";
    Bookmark => "bookmark", "<path d=\"M4.25 2.25h7.5v11.5L8 11l-3.75 2.75Z\"/>";
    Split => "rectangle.split.2x1", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M8 2.75v10.5\"/>";
    Reader => "text.justify", "<path d=\"M3 4h10M3 7h10M3 10h10M3 13h6\"/>";
    TextFormat => "textformat", "<path d=\"M1.75 12.75 4.6 5.75l2.85 7M2.8 10.25h3.6M8.25 12.75 11.4 3.25l3.1 9.5M9.4 9.5h4.1\"/>";
    DocPlaintext => "doc.plaintext", "<rect x=\"3\" y=\"1\" width=\"10\" height=\"14\" rx=\"2\"/><path d=\"M5.5 4.75h5M5.5 7.5h5M5.5 10.25h3\"/>";
    Sliders => "slider.horizontal.3", "<path d=\"M2 4h1.75M7.25 4H14M2 8h6.25M11.75 8H14M2 12h2.75M8.25 12H14\"/><circle cx=\"5.5\" cy=\"4\" r=\"1.75\"/><circle cx=\"10\" cy=\"8\" r=\"1.75\"/><circle cx=\"6.5\" cy=\"12\" r=\"1.75\"/>";
    Speaker => "speaker.wave.2", "<path d=\"M2.5 6h2.25L8 3.25v9.5L4.75 10H2.5Z\"/><path d=\"M10.5 5.75a3 3 0 0 1 0 4.5M12.5 3.75a6 6 0 0 1 0 8.5\"/>";
    SpeakerSlash => "speaker.slash", "<path d=\"M2.5 6h2.25L8 3.25v9.5L4.75 10H2.5Z\"/><path d=\"M10.25 6l4 4M14.25 6l-4 4\"/>";
    Globe => "globe", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M1.75 8h12.5M8 1.75c1.75 1.9 2.6 4 2.6 6.25S9.75 12.35 8 14.25M8 1.75C6.25 3.65 5.4 5.75 5.4 8s.85 4.35 2.6 6.25\"/>";
    Search => "magnifyingglass", "<circle cx=\"7\" cy=\"7\" r=\"4.75\"/><path d=\"M10.5 10.5 14 14\"/>";
    Gear => "gearshape", "<circle cx=\"8\" cy=\"8\" r=\"2.25\"/><circle cx=\"8\" cy=\"8\" r=\"4.5\"/><path d=\"M8 1.75v1.75M8 12.5v1.75M1.75 8H3.5M12.5 8h1.75M3.6 3.6l1.2 1.2M11.2 11.2l1.2 1.2M3.6 12.4l1.2-1.2M11.2 4.8l1.2-1.2\"/>";
    Trash => "trash", "<path d=\"M2.75 4.25h10.5M6.25 4.25V2.75h3.5v1.5M4 4.25l.7 9h6.6l.7-9M6.75 6.75v4M9.25 6.75v4\"/>";
    Copy => "doc.on.doc", "<rect x=\"5.25\" y=\"5.25\" width=\"8.5\" height=\"8.5\" rx=\"1.75\"/><path d=\"M10.75 5.25v-1.5a1.5 1.5 0 0 0-1.5-1.5h-5.5a1.5 1.5 0 0 0-1.5 1.5v5.5a1.5 1.5 0 0 0 1.5 1.5h1.5\"/>";
    Folder => "folder", "<path d=\"M1.75 4.25a1.5 1.5 0 0 1 1.5-1.5h3l1.5 1.75h5a1.5 1.5 0 0 1 1.5 1.5v6.25a1.5 1.5 0 0 1-1.5 1.5h-9.5a1.5 1.5 0 0 1-1.5-1.5Z\"/>";
    Star => "star", "<path d=\"M8 1.75l1.9 3.9 4.3.6-3.1 3 .75 4.25L8 11.5l-3.85 2 .75-4.25-3.1-3 4.3-.6Z\"/>";
    History => "clock.arrow.circlepath", "<path d=\"M2.25 8a5.75 5.75 0 1 0 1.7-4.1L1.9 5.95\"/><path d=\"M1.9 2.25v3.7h3.7M8 5v3.25l2.25 1.5\"/>";
    Puzzle => "puzzlepiece", "<path d=\"M2.75 5.25H5.5a1.5 1.5 0 1 1 3 0h2.25V7.5a1.5 1.5 0 1 1 0 3v2.75h-8Z\"/>";
    Sync => "arrow.triangle.2.circlepath", "<path d=\"M13.25 6.5A5.5 5.5 0 0 0 3.1 5.25M2.75 9.5a5.5 5.5 0 0 0 10.15 1.25M3.1 2.25v3h3M12.9 13.75v-3h-3\"/>";
    Check => "checkmark", "<path d=\"M3.25 8.25 6.5 11.5l6.25-7\"/>";
    Warning => "exclamationmark.triangle", "<path d=\"M8 2.25 14.25 13.25H1.75Z\"/><path d=\"M8 6.25v3.25M8 11.4v.1\"/>";
    Pin => "pin", "<path d=\"M5.75 2.25h4.5M6.75 2.25v4L4.5 9h7l-2.25-2.75v-4M8 9v4.75\"/>";
    Incognito => "eyeglasses", "<circle cx=\"4.5\" cy=\"9.5\" r=\"2.5\"/><circle cx=\"11.5\" cy=\"9.5\" r=\"2.5\"/><path d=\"M7 9.25c.65-.5 1.35-.5 2 0M2 9.25 3 5.5M14 9.25 13 5.5\"/>";
    ArdiaMark => "ardia.mark", "<circle cx=\"7.75\" cy=\"2.75\" r=\"2.75\" fill=\"#000\" stroke=\"none\"/><path d=\"M.5 11.25V8C.5 6.5 1.5 5.5 3 5.5S6 6.5 7.5 8Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M.5 12.25 10 6c.75-.5 1.5-.6 2.5-.5 1.75.25 3 1 3 2.5v4.5c0 1.5-1 2.5-2.5 2.5H3c-1.5 0-2.5-1-2.5-2Z\" fill=\"#000\" stroke=\"none\"/>";
    Mic => "mic", "<rect x=\"5.75\" y=\"1.75\" width=\"4.5\" height=\"7.5\" rx=\"2.25\"/><path d=\"M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.25\"/>";
    ArrowUp => "arrow.up", "<path d=\"M8 13V3.25M3.75 7.5 8 3.25l4.25 4.25\"/>";
    ArrowDown => "arrow.down", "<path d=\"M8 3v9.75M3.75 8.5 8 12.75l4.25-4.25\"/>";
    MoonZzz => "moon.zzz", "<path d=\"M10.25 9.9A5 5 0 0 1 5.6 3.25a5 5 0 1 0 4.65 6.65Z\"/><path d=\"M10 2.25h3l-3 3.5h3\"/>";
    Return => "return", "<path d=\"M13 3.5v3.75A1.75 1.75 0 0 1 11.25 9H3.5M6.25 6 3.25 9l3 3\"/>";
    Link => "link", "<path d=\"M7 9a3 3 0 0 0 4.24 0l2-2a3 3 0 0 0-4.24-4.24l-.75.75M9 7a3 3 0 0 0-4.24 0l-2 2a3 3 0 0 0 4.24 4.24l.75-.75\"/>";
    Share => "square.and.arrow.up", "<path d=\"M8 1.75v8M5 4.5l3-3 3 3M5.25 6.5h-1A1.25 1.25 0 0 0 3 7.75v5A1.25 1.25 0 0 0 4.25 14h7.5A1.25 1.25 0 0 0 13 12.75v-5a1.25 1.25 0 0 0-1.25-1.25h-1\"/>";
    LineThree => "line.3.horizontal", "<path d=\"M2.75 4.25h10.5M2.75 8h10.5M2.75 11.75h10.5\"/>";
    Ellipsis => "ellipsis", "<circle cx=\"3.5\" cy=\"8\" r=\"1.15\" fill=\"#000\" stroke=\"none\"/><circle cx=\"8\" cy=\"8\" r=\"1.15\" fill=\"#000\" stroke=\"none\"/><circle cx=\"12.5\" cy=\"8\" r=\"1.15\" fill=\"#000\" stroke=\"none\"/>";
    Tv => "tv", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"8.5\" rx=\"1.5\"/><path d=\"M5.5 13.75h5M8 11.25v2.5\"/>";
    Display => "display", "<rect x=\"1.75\" y=\"2.25\" width=\"12.5\" height=\"8.75\" rx=\"1.25\"/><path d=\"M6.25 11v2.75M9.75 11v2.75M4.75 13.75h6.5\"/>";
    Person => "person", "<circle cx=\"8\" cy=\"5.25\" r=\"2.75\"/><path d=\"M2.75 14a5.25 5.25 0 0 1 10.5 0\"/>";
    PersonPair => "person.2.fill", "<circle cx=\"6\" cy=\"5.5\" r=\"2.25\" fill=\"#000\"/><circle cx=\"11\" cy=\"6\" r=\"1.9\" fill=\"#000\"/><path d=\"M1.75 13.25a4.25 4.25 0 0 1 8.5 0Z\" fill=\"#000\"/><path d=\"M10.75 9.5a3.5 3.5 0 0 1 3.5 3.75h-2.5\" fill=\"#000\"/>";
    HalfCircle => "circle.lefthalf.filled", "<circle cx=\"8\" cy=\"8\" r=\"6\"/><path d=\"M8 2a6 6 0 0 0 0 12Z\" fill=\"#000\"/>";
    Wand => "wand.and.rays", "<path d=\"M2.5 13.5 9.5 6.5\"/><path d=\"M11 2v2M11 7v2M8.5 4.5h-2M15 4.5h-2M13 2.5l-1 1M13 6.5l-1-1\"/>";
    Pause => "pause", "<path d=\"M5.5 3.5v9M10.5 3.5v9\"/>";
    Play => "play", "<path d=\"M5 3.25v9.5L12.75 8Z\" fill=\"#000\"/>";
    BackwardEndFill => "backward.end.fill", "<rect x=\"2.25\" y=\"3.25\" width=\"2\" height=\"9.5\" rx=\"0.9\" fill=\"#000\" stroke=\"none\"/><path d=\"M5.9 8 13 3.75v8.5Z\" fill=\"#000\" stroke-width=\"1.1\"/>";
    ForwardEndFill => "forward.end.fill", "<path d=\"M10.1 8 3 3.75v8.5Z\" fill=\"#000\" stroke-width=\"1.1\"/><rect x=\"11.75\" y=\"3.25\" width=\"2\" height=\"9.5\" rx=\"0.9\" fill=\"#000\" stroke=\"none\"/>";
    Gobackward15 => "gobackward.15", "<path d=\"M7.3 3.28A5.5 5.5 0 1 1 3 6.45M9.1 1.5 7.1 3.28 9.1 5.05\" stroke-width=\"1.3\"/><path d=\"M5.1 8.1 6.2 7.1v4.1M10.7 7.1H8.4v1.8h1.15a1.15 1.15 0 0 1 0 2.3H8.25\" stroke-width=\"1.15\"/>";
    Goforward15 => "goforward.15", "<path d=\"M8.7 3.28A5.5 5.5 0 1 0 13 6.45M6.9 1.5 8.9 3.28 6.9 5.05\" stroke-width=\"1.3\"/><path d=\"M5.1 8.1 6.2 7.1v4.1M10.7 7.1H8.4v1.8h1.15a1.15 1.15 0 0 1 0 2.3H8.25\" stroke-width=\"1.15\"/>";
    Camera => "video", "<rect x=\"1.75\" y=\"4.25\" width=\"9\" height=\"7.5\" rx=\"1.75\"/><path d=\"m10.75 7 3.5-2v6l-3.5-2\"/>";
    Location => "location", "<path d=\"M14 2 2 7l5 2 2 5Z\"/>";
    Bell => "bell", "<path d=\"M4 11V7a4 4 0 0 1 8 0v4l1.25 1.5H2.75ZM6.5 14h3\"/>";
    Clipboard => "clipboard", "<rect x=\"3.25\" y=\"2.75\" width=\"9.5\" height=\"11.5\" rx=\"1.75\"/><path d=\"M6 2.75h4v1.5H6Z\"/>";
    Cast => "airplayvideo", "<path d=\"M3.75 11.25h-.5a1.5 1.5 0 0 1-1.5-1.5v-6a1.5 1.5 0 0 1 1.5-1.5h9.5a1.5 1.5 0 0 1 1.5 1.5v6a1.5 1.5 0 0 1-1.5 1.5h-.5\"/><path d=\"M5.5 13.75h5L8 11Z\" fill=\"#000\"/>";
    PictureInPicture => "pip", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"8\" y=\"8\" width=\"4.25\" height=\"3.25\" rx=\".75\" fill=\"#000\"/>";
    PipEnter => "pip.enter", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"8.75\" y=\"8.25\" width=\"3.5\" height=\"3\" rx=\".75\" fill=\"#000\"/><path d=\"M4.5 5.25 7.25 8M7.25 5.75V8H5\"/>";
    PipExit => "pip.exit", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"8.75\" y=\"8.25\" width=\"3.5\" height=\"3\" rx=\".75\" fill=\"#000\"/><path d=\"M7.25 8 4.5 5.25M4.5 7.5V5.25h2.25\"/>";
    Eye => "eye", "<path d=\"M1.5 8s2.4-4.75 6.5-4.75S14.5 8 14.5 8s-2.4 4.75-6.5 4.75S1.5 8 1.5 8Z\"/><circle cx=\"8\" cy=\"8\" r=\"2\"/>";
    Sparkles => "sparkles", "<path d=\"M7 2.5l1.1 3.4 3.4 1.1-3.4 1.1L7 11.5 5.9 8.1 2.5 7l3.4-1.1ZM12.5 10.5l.5 1.5 1.5.5-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5Z\"/>";
    Undo => "arrow.uturn.backward", "<path d=\"M5.5 3.25 2.75 6l2.75 2.75M2.75 6h7a3.5 3.5 0 0 1 0 7H7\"/>";
    Download => "arrow.down.to.line", "<path d=\"M8 2v8.25M4.75 7 8 10.25 11.25 7M3 13.75h10\"/>";
    Import => "arrow.up.to.line", "<path d=\"M8 14V5.75M4.75 9 8 5.75 11.25 9M3 2.25h10\"/>";
    Key => "key", "<circle cx=\"5.25\" cy=\"10.75\" r=\"3\"/><path d=\"M7.4 8.6 13.5 2.5M11.25 4.75l1.75 1.75M9.75 6.25 11 7.5\"/>";
    Palette => "paintpalette", "<path d=\"M8 1.75a6.25 6.25 0 1 0 0 12.5c.9 0 1.35-.6 1.35-1.3 0-.4-.2-.75-.45-1-.25-.3-.4-.6-.4-1 0-.75.6-1.35 1.35-1.35h1.6a2.8 2.8 0 0 0 2.8-2.8c0-3.35-2.8-6.05-6.25-6.05Z\"/><circle cx=\"5\" cy=\"6.75\" r=\".9\" fill=\"#000\" stroke=\"none\"/><circle cx=\"7.75\" cy=\"4.6\" r=\".9\" fill=\"#000\" stroke=\"none\"/><circle cx=\"10.75\" cy=\"5.75\" r=\".9\" fill=\"#000\" stroke=\"none\"/>";
    Keyboard => "keyboard", "<rect x=\"1.75\" y=\"3.75\" width=\"12.5\" height=\"8.5\" rx=\"1.75\"/><path d=\"M4.25 6.5h.01M6.75 6.5h.01M9.25 6.5h.01M11.75 6.5h.01M5 9.5h6\"/>";
    CreditCard => "creditcard", "<rect x=\"1.75\" y=\"3.25\" width=\"12.5\" height=\"9.5\" rx=\"1.75\"/><path d=\"M1.75 6.5h12.5M4.25 10h2.5\"/>";
    Plug => "powerplug", "<path d=\"M5.5 1.75v3M10.5 1.75v3M3.75 4.75h8.5v2.5a4.25 4.25 0 0 1-8.5 0ZM8 11.5v2.75\"/>";
    Window => "macwindow", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M1.75 5.75h12.5\"/>";
    Square => "square", "<rect x=\"3.5\" y=\"3.5\" width=\"9\" height=\"9\" rx=\"1.25\"/>";
    Tabs => "square.on.square", "<rect x=\"3.75\" y=\"4.75\" width=\"10.5\" height=\"9\" rx=\"1.75\"/><path d=\"M1.75 11V3.75A1.75 1.75 0 0 1 3.5 2h7.25\"/>";
    Layers => "square.stack.3d.up", "<path d=\"M8 2.5 13.5 5.25 8 8 2.5 5.25Z\"/><path d=\"M2.5 8 8 10.75 13.5 8\"/><path d=\"M2.5 10.75 8 13.5 13.5 10.75\"/>";
    Wrench => "wrench", "<path d=\"M10.4 2.1a3.5 3.5 0 0 0-4.2 4.6L2.25 10.65a1.6 1.6 0 0 0 2.25 2.25l3.95-3.95a3.5 3.5 0 0 0 4.6-4.2l-2.05 2.05-1.8-.45-.45-1.8Z\"/>";
    Info => "info.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M8 7.25v4M8 4.9v.1\"/>";
    Sun => "sun.max", "<circle cx=\"8\" cy=\"8\" r=\"2.75\"/><path d=\"M8 1.5v1.25M8 13.25v1.25M1.5 8h1.25M13.25 8h1.25M3.4 3.4l.9.9M11.7 11.7l.9.9M3.4 12.6l.9-.9M11.7 4.3l.9-.9\"/>";
    Moon => "moon", "<path d=\"M13.25 9.5A5.75 5.75 0 1 1 6.5 2.75a4.5 4.5 0 0 0 6.75 6.75Z\"/>";
    Calculator => "plus.forwardslash.minus", "<rect x=\"3\" y=\"1.75\" width=\"10\" height=\"12.5\" rx=\"1.75\"/><path d=\"M5.5 4.75h5M5.75 8h.01M8 8h.01M10.25 8h.01M5.75 11h.01M8 11h.01M10.25 11h.01\"/>";
    Bang => "exclamationmark", "<path d=\"M8 2.75v7M8 12.75v.25\"/>";
    Command => "command", "<path d=\"M5.25 5.25h5.5v5.5h-5.5ZM5.25 5.25V3.9a1.4 1.4 0 1 0-1.35 1.35h1.35M10.75 5.25h1.35a1.4 1.4 0 1 0-1.35-1.35ZM10.75 10.75v1.35a1.4 1.4 0 1 0 1.35-1.35ZM5.25 10.75H3.9a1.4 1.4 0 1 0 1.35 1.35Z\"/>";
    DevTools => "chevron.left.forwardslash.chevron.right", "<path d=\"M5 4.5 1.75 8 5 11.5M11 4.5 14.25 8 11 11.5M9.25 3 6.75 13\"/>";
    Laptop => "laptopcomputer", "<rect x=\"2.75\" y=\"3.25\" width=\"10.5\" height=\"7.5\" rx=\"1.25\"/><path d=\"M1.25 13h13.5\"/>";
    Iphone => "iphone", "<rect x=\"4.75\" y=\"1.25\" width=\"6.5\" height=\"13.5\" rx=\"1.5\"/><path d=\"M7 3h2\"/>";
    DesktopComputer => "desktopcomputer", "<rect x=\"1.75\" y=\"2.25\" width=\"12.5\" height=\"8.75\" rx=\"1.25\"/><path d=\"M8 11v2.75M5.25 13.75h5.5\"/>";
    MacbookAndIphone => "macbook.and.iphone", "<rect x=\"1.75\" y=\"3.25\" width=\"8.5\" height=\"6.5\" rx=\"1\"/><path d=\"M0.75 12h8.5\"/><rect x=\"11.25\" y=\"5.25\" width=\"4\" height=\"7.5\" rx=\"1\"/>";
    PersonTwo => "person.2", "<circle cx=\"6\" cy=\"5.5\" r=\"2.25\"/><circle cx=\"11\" cy=\"6\" r=\"1.9\"/><path d=\"M1.75 13.25a4.25 4.25 0 0 1 8.5 0\"/><path d=\"M10.75 9.5a3.5 3.5 0 0 1 3.5 3.75\"/>";
    PersonBadgePlus => "person.crop.circle.badge.plus", "<circle cx=\"7\" cy=\"8.5\" r=\"5.75\"/><circle cx=\"7\" cy=\"7.25\" r=\"2\"/><path d=\"M3.5 12.5a4 4 0 0 1 7 0\"/><path d=\"M13 1.5v4M11 3.5h4\"/>";
    IcloudSlash => "icloud.slash", "<path d=\"M4.5 12.5h7a3 3 0 0 0 .4-6a4 4 0 0 0-7.6 1A2.5 2.5 0 0 0 4.5 12.5Z\"/><path d=\"M2 2l12 12\"/>";
    Grid => "square.grid.2x2", "<rect x=\"2\" y=\"2\" width=\"5\" height=\"5\" rx=\"1.25\"/><rect x=\"9\" y=\"2\" width=\"5\" height=\"5\" rx=\"1.25\"/><rect x=\"2\" y=\"9\" width=\"5\" height=\"5\" rx=\"1.25\"/><rect x=\"9\" y=\"9\" width=\"5\" height=\"5\" rx=\"1.25\"/>";
    TopStrip => "menubar.rectangle", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M1.75 6h12.5M5 4.4h.01M7.5 4.4h.01\"/>";
    SidebarRight => "sidebar.right", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2.5\"/><path d=\"M10 2.75v10.5M11.5 5.4h.9M11.5 7.4h.9\"/>";
    BookmarkFill => "bookmark.fill", "<path d=\"M4.25 2.25h7.5v11.5L8 11l-3.75 2.75Z\" fill=\"#000\"/>";
    ZoomIn => "plus.magnifyingglass", "<circle cx=\"7\" cy=\"7\" r=\"4.75\"/><path d=\"M10.5 10.5 14 14M7 4.9v4.2M4.9 7h4.2\"/>";
    ZoomOut => "minus.magnifyingglass", "<circle cx=\"7\" cy=\"7\" r=\"4.75\"/><path d=\"M10.5 10.5 14 14M4.9 7h4.2\"/>";
    LockWarning => "lock.open.trianglebadge.exclamationmark.fill", "<path d=\"M3.5 7h6.25a1.5 1.5 0 0 1 1.5 1.5v.5L8.5 14.25H3.5A1.5 1.5 0 0 1 2 12.75V8.5A1.5 1.5 0 0 1 3.5 7Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M4.25 7V4.75a2.75 2.75 0 0 1 5.4-.75\"/><path d=\"M12.25 8.75 15 14.25H9.5Z\" fill=\"#000\" stroke=\"none\"/>";
    PopupBlocked => "macwindow.badge.plus", "<path d=\"M9 13.25H3.75a2 2 0 0 1-2-2v-6.5a2 2 0 0 1 2-2h8.5a2 2 0 0 1 2 2V8.5M1.75 5.75h12.5M12.5 10.5v4M10.5 12.5h4\"/>";
    TvMedia => "tv.and.mediabox.fill", "<rect x=\"1.25\" y=\"2.5\" width=\"10.5\" height=\"8\" rx=\"1.5\" fill=\"#000\" stroke=\"none\"/><path d=\"M4.5 13h4.25\"/><rect x=\"12.5\" y=\"5.5\" width=\"2.5\" height=\"8\" rx=\".75\" fill=\"#000\" stroke=\"none\"/>";
    PuzzleExtension => "puzzlepiece.extension", "<path d=\"M2.75 5.25H5.5a1.5 1.5 0 1 1 3 0h2.25V7.5a1.5 1.5 0 1 1 0 3v2.75h-8v-2.5a1.5 1.5 0 1 0 0-3Z\"/>";
    Dot => "circle.fill", "<circle cx=\"8\" cy=\"8\" r=\"3\" fill=\"#000\" stroke=\"none\"/>";
    TvAndMediabox => "tv.and.mediabox", "<rect x=\"1.25\" y=\"2.5\" width=\"10.5\" height=\"7.5\" rx=\"1.25\"/><path d=\"M4.25 12.75h4.5\"/><rect x=\"12.75\" y=\"5.25\" width=\"2.25\" height=\"7.5\" rx=\"0.75\"/>";
    HifiSpeaker => "hifispeaker", "<rect x=\"4\" y=\"1.75\" width=\"8\" height=\"12.5\" rx=\"1.75\"/><circle cx=\"8\" cy=\"9.75\" r=\"2.25\"/><circle cx=\"8\" cy=\"4.6\" r=\"0.9\"/>";
    HifiSpeakers => "hifispeaker.2", "<rect x=\"1.75\" y=\"3\" width=\"6.5\" height=\"11\" rx=\"1.5\"/><circle cx=\"5\" cy=\"10\" r=\"1.8\"/><path d=\"M9.75 3h3a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-3\"/>";
    PinSlash => "pin.slash", "<path d=\"M5.75 2.25h4.5M6.75 2.25v4L4.5 9h7l-2.25-2.75v-4M8 9v4.75M2.5 2.5l11 11\"/>";
    PinFill => "pin.fill", "<path d=\"M5.75 2.25h4.5M6.75 2.25v4L4.5 9h7l-2.25-2.75v-4Z\" fill=\"#000\"/><path d=\"M8 9v4.75\"/>";
    ChevronUpDown => "chevron.up.chevron.down", "<path d=\"M5 6.25 8 3.25l3 3M5 9.75l3 3 3-3\"/>";
    CheckCircleFill => "checkmark.circle.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M5.25 8.25 7.25 10.25 10.75 6\" stroke=\"#000\" stroke-width=\"1.6\"/></mask></defs><circle cx=\"8\" cy=\"8\" r=\"6.75\" fill=\"#000\" stroke=\"none\" mask=\"url(#c)\"/>";
    WarningFill => "exclamationmark.triangle.fill", "<defs><mask id=\"w\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M8 6v3.5M8 11.5v.25\" stroke=\"#000\" stroke-width=\"1.6\"/></mask></defs><path d=\"M8 1.75 14.75 13.75H1.25Z\" fill=\"#000\" mask=\"url(#w)\"/>";
    ExclamationCircleFill => "exclamationmark.circle.fill", "<defs><mask id=\"x\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M8 4.75v3.75M8 10.75v.25\" stroke=\"#000\" stroke-width=\"1.6\"/></mask></defs><circle cx=\"8\" cy=\"8\" r=\"6.75\" fill=\"#000\" stroke=\"none\" mask=\"url(#x)\"/>";
    Clock => "clock", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M8 4.5V8l2.5 1.5\"/>";
    StopCircle => "stop.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><rect x=\"5.75\" y=\"5.75\" width=\"4.5\" height=\"4.5\" rx=\"0.75\"/>";
    ScreenShare => "rectangle.inset.filled", "<rect x=\"1.75\" y=\"3\" width=\"12.5\" height=\"10\" rx=\"1.75\"/><rect x=\"4.25\" y=\"5.5\" width=\"7.5\" height=\"5\" rx=\"0.75\" fill=\"#000\"/>";
    ScreenSharePerson => "rectangle.inset.filled.and.person.filled", "<path d=\"M8.4 11.25H2.75a1.5 1.5 0 0 1-1.5-1.5v-6a1.5 1.5 0 0 1 1.5-1.5h8.5a1.5 1.5 0 0 1 1.5 1.5v.75\" stroke-width=\"1.25\"/><rect x=\"3.25\" y=\"4.25\" width=\"6\" height=\"4.5\" rx=\"0.6\" fill=\"#000\" stroke=\"none\"/><circle cx=\"12.5\" cy=\"7.75\" r=\"1.7\" fill=\"#000\" stroke=\"none\"/><path d=\"M9.6 13.75c0-1.95 1.3-3.25 2.9-3.25s2.9 1.3 2.9 3.25Z\" fill=\"#000\" stroke=\"none\"/>";
    Expand => "arrow.up.left.and.arrow.down.right", "<path d=\"M2.75 7V2.75H7M2.75 2.75l4.5 4.5M13.25 9v4.25H9M13.25 13.25l-4.5-4.5\"/>";
    SplitVertical => "rectangle.split.1x2", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M1.75 8h12.5\"/>";
    SwapVertical => "arrow.up.arrow.down", "<path d=\"M5 13V3M2.75 5.25 5 3l2.25 2.25M11 3v10M8.75 10.75 11 13l2.25-2.25\"/>";
    SwapHorizontal => "arrow.left.arrow.right", "<path d=\"M3 5h10M10.75 2.75 13 5l-2.25 2.25M13 11H3M5.25 8.75 3 11l2.25 2.25\"/>";
    HalfLeft => "rectangle.lefthalf.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M3.75 2.75H8v10.5H3.75a2 2 0 0 1-2-2v-6.5a2 2 0 0 1 2-2Z\" fill=\"#000\"/>";
    HalfRight => "rectangle.righthalf.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M8 2.75h4.25a2 2 0 0 1 2 2v6.5a2 2 0 0 1-2 2H8Z\" fill=\"#000\"/>";
    HalfTop => "rectangle.tophalf.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M1.75 8V4.75a2 2 0 0 1 2-2h8.5a2 2 0 0 1 2 2V8Z\" fill=\"#000\"/>";
    HalfBottom => "rectangle.bottomhalf.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M1.75 8h12.5v3.25a2 2 0 0 1-2 2h-8.5a2 2 0 0 1-2-2Z\" fill=\"#000\"/>";
    PlusApp => "plus.app", "<rect x=\"2\" y=\"2\" width=\"12\" height=\"12\" rx=\"3.25\"/><path d=\"M8 5v6M5 8h6\"/>";
    FolderBadgePlus => "folder.badge.plus", "<path d=\"M9 13.25H3.25a1.5 1.5 0 0 1-1.5-1.5v-7.5a1.5 1.5 0 0 1 1.5-1.5h3l1.5 1.75h5a1.5 1.5 0 0 1 1.5 1.5V8.5M12.5 10.5v4M10.5 12.5h4\"/>";
    PlusSquareOnSquare => "plus.square.on.square", "<rect x=\"3.75\" y=\"4.75\" width=\"10.5\" height=\"9\" rx=\"1.75\"/><path d=\"M1.75 11V3.75A1.75 1.75 0 0 1 3.5 2h7.25M9 6.75v5M6.5 9.25h5\"/>";
    ArrowRight => "arrow.right", "<path d=\"M3 8h9.75M8.5 3.75 12.75 8 8.5 12.25\"/>";
    ArrowUpRight => "arrow.up.right", "<path d=\"M4.5 11.5 11.5 4.5M5.75 4.5h5.75v5.75\"/>";
    ArrowUpLeft => "arrow.up.left", "<path d=\"M11.5 11.5 4.5 4.5M10.25 4.5H4.5v5.75\"/>";
    EqualCircle => "equal.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M5.5 6.75h5M5.5 9.25h5\"/>";
    Doc => "doc", "<path d=\"M4.25 1.75h4.75l2.75 2.75v9.75h-7.5Z\"/><path d=\"M9 1.75V4.5h2.75\"/>";
    Stethoscope => "stethoscope", "<path d=\"M3.5 2v3.5a2.75 2.75 0 0 0 5.5 0V2M6.25 8.25v1.5a3 3 0 0 0 6 0V8\"/><circle cx=\"12.25\" cy=\"6.75\" r=\"1.25\"/>";
    TextSearch => "text.magnifyingglass", "<path d=\"M2 4h7M2 7h4M2 10h3\"/><circle cx=\"10.5\" cy=\"9.5\" r=\"2.75\"/><path d=\"m12.5 11.5 2 2\"/>";
    Pencil => "pencil", "<path d=\"M10.75 2.75l2.5 2.5-7.5 7.5-3.25.75.75-3.25Z\"/><path d=\"M9.25 4.25l2.5 2.5\"/>";
    CameraViewfinder => "camera.viewfinder", "<path d=\"M1.75 4.75v-1.5a1.5 1.5 0 0 1 1.5-1.5h1.5M11.25 1.75h1.5a1.5 1.5 0 0 1 1.5 1.5v1.5M14.25 11.25v1.5a1.5 1.5 0 0 1-1.5 1.5h-1.5M4.75 14.25h-1.5a1.5 1.5 0 0 1-1.5-1.5v-1.5\"/><rect x=\"4.25\" y=\"5.5\" width=\"7.5\" height=\"5.5\" rx=\"1\"/><circle cx=\"8\" cy=\"8.25\" r=\"1.4\"/>";
    Photo => "photo", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><circle cx=\"5.5\" cy=\"6.25\" r=\"1.25\"/><path d=\"M1.75 11.5 5.5 8.5l2.5 2 2.75-2.75 3.5 3.25\"/>";
    EyeSlash => "eye.slash", "<path d=\"M1.5 8s2.4-4.75 6.5-4.75S14.5 8 14.5 8s-2.4 4.75-6.5 4.75S1.5 8 1.5 8Z\"/><circle cx=\"8\" cy=\"8\" r=\"2\"/><path d=\"M2.75 2.75l10.5 10.5\"/>";
    PersonCropCircle => "person.crop.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><circle cx=\"8\" cy=\"6.5\" r=\"2.25\"/><path d=\"M4 12.4a4.6 4.6 0 0 1 8 0\"/>";
    QuestionCircle => "questionmark.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M6.1 6.2a1.95 1.95 0 1 1 2.65 1.85c-.5.2-.75.55-.75 1.05v.4M8 11.1v.1\"/>";
    LockFill => "lock.fill", "<rect x=\"3.25\" y=\"7\" width=\"9.5\" height=\"7\" rx=\"1.75\" fill=\"#000\"/><path d=\"M5.25 7V5a2.75 2.75 0 0 1 5.5 0v2\"/>";
    PlayTv => "play.tv", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"9\" rx=\"2\"/><path d=\"M5.5 14h5M6.75 5.25v4l3.25-2Z\"/>";
    RecordCircle => "record.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><circle cx=\"8\" cy=\"8\" r=\"3.25\" fill=\"#000\"/>";
    Terminal => "terminal", "<path d=\"M3.25 4.75 6.75 8l-3.5 3.25M8.25 11.25h4.5\"/>";
    HouseFill => "house.fill", "<path d=\"M8 2 1.75 7.75H3.5v5.75h3.25v-3.75h2.5v3.75h3.25V7.75h1.75Z\" fill=\"#000\" stroke-width=\"1\"/>";
    BriefcaseFill => "briefcase.fill", "<path d=\"M5.75 4.5V3.25a1 1 0 0 1 1-1h2.5a1 1 0 0 1 1 1V4.5\" stroke-width=\"1.3\"/><path d=\"M3 4.5h10a1.75 1.75 0 0 1 1.75 1.75v1.9H1.25v-1.9A1.75 1.75 0 0 1 3 4.5ZM1.25 9.15h13.5V12A1.75 1.75 0 0 1 13 13.75H3A1.75 1.75 0 0 1 1.25 12Z\" fill=\"#000\" stroke=\"none\"/>";
    GraduationcapFill => "graduationcap.fill", "<path d=\"M8 2.25.75 5.75 8 9.25l7.25-3.5Z\" fill=\"#000\" stroke-width=\"1\"/><path d=\"M3.5 8.1v3.15c0 1.2 2 2.5 4.5 2.5s4.5-1.3 4.5-2.5V8.1L8 10.3Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M14.25 6.5v4.25\" stroke-width=\"1.1\"/>";
    HammerFill => "hammer.fill", "<path d=\"M8.4 7.4l-5.9 6.1\" stroke-width=\"2.4\"/><path d=\"M14.4 5.6 10.7 1.9c-1.4-.9-3.6-.9-5.4.4l1.4 1 -1.3 1.3 3.3 3.3 1.4-1.4 1.8 1.6Z\" fill=\"#000\" stroke-width=\"1\"/>";
    BookClosedFill => "book.closed.fill", "<path d=\"M4.6 1.75H13v10H4.6A1.6 1.6 0 0 0 3 13.35V3.35a1.6 1.6 0 0 1 1.6-1.6Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M3.25 13.4c0-.75.6-1.1 1.35-1.1H13v2H4.6c-.75 0-1.35-.25-1.35-.9Z\" stroke-width=\"1\"/>";
    MusicNote => "music.note", "<path d=\"M10.25 11.25V1.75L13.5 3v2.75l-3.25-1.25\" stroke-width=\"1.5\"/><ellipse cx=\"7.75\" cy=\"11.75\" rx=\"2.75\" ry=\"2.25\" fill=\"#000\" stroke=\"none\"/>";
    CameraFill => "camera.fill", "<path fill-rule=\"evenodd\" d=\"M5.6 2.75h4.8l1.1 1.75h1.75A1.75 1.75 0 0 1 15 6.25v6A1.75 1.75 0 0 1 13.25 14H2.75A1.75 1.75 0 0 1 1 12.25v-6A1.75 1.75 0 0 1 2.75 4.5H4.5ZM8 6.1a3.1 3.1 0 1 0 0 6.2 3.1 3.1 0 1 0 0-6.2Z\" fill=\"#000\" stroke=\"none\"/><circle cx=\"8\" cy=\"9.2\" r=\"2\" fill=\"#000\" stroke=\"none\"/>";
    GamecontrollerFill => "gamecontroller.fill", "<path fill-rule=\"evenodd\" d=\"M4.6 3.75h6.8c1.9 0 2.95 1.2 3.35 3.2l.7 3.6c.3 1.55-.45 2.7-1.75 2.7-.95 0-1.55-.55-2.05-1.3l-.7-1.05H5.05l-.7 1.05c-.5.75-1.1 1.3-2.05 1.3C1 13.25.25 12.1.55 10.55l.7-3.6c.4-2 1.45-3.2 3.35-3.2ZM4.25 6v1.35H2.9v1.1h1.35V9.8h1.1V8.45H6.7v-1.1H5.35V6ZM11.4 5.9a.8.8 0 1 0 0 1.6.8.8 0 1 0 0-1.6ZM12.9 7.65a.8.8 0 1 0 0 1.6.8.8 0 1 0 0-1.6Z\" fill=\"#000\" stroke=\"none\"/>";
    CartFill => "cart.fill", "<path d=\"M.9 2.25h2.15l1.9 8.5h8.1\" stroke-width=\"1.4\"/><path d=\"M3.6 4h10.9l-1.25 5H4.7Z\" fill=\"#000\" stroke-width=\"1\"/><circle cx=\"5.9\" cy=\"13.25\" r=\"1.25\" fill=\"#000\" stroke=\"none\"/><circle cx=\"11.9\" cy=\"13.25\" r=\"1.25\" fill=\"#000\" stroke=\"none\"/>";
    BanknoteFill => "banknote.fill", "<path fill-rule=\"evenodd\" d=\"M2.5 3.5h11A1.5 1.5 0 0 1 15 5v6a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 11V5a1.5 1.5 0 0 1 1.5-1.5ZM8 5.1a2.4 2.9 0 1 0 0 5.8 2.4 2.9 0 1 0 0-5.8Z\" fill=\"#000\" stroke=\"none\"/>";
    Airplane => "airplane", "<path d=\"M15 8c0-.65-.65-1.05-1.45-1.05H10.1L6.6 1.5H5.15l1.7 5.45H3.6L2.35 5.1H1.25L1.85 8l-.6 2.9h1.1l1.25-1.85h3.25l-1.7 5.45H6.6l3.5-5.45h3.45C14.35 9.05 15 8.65 15 8Z\" fill=\"#000\" stroke-width=\"1\"/>";
    FigureRun => "figure.run", "<circle cx=\"10.6\" cy=\"2.4\" r=\"1.55\" fill=\"#000\" stroke=\"none\"/><path d=\"M4.6 6.6 6.6 4.9h2.6l1.5 2.4 2.2.6M9.2 4.9 7.1 9.1l2.5 2.1-.9 3.2M7.1 9.1l-1.7 2.6-2.9.4\" stroke-width=\"1.75\"/>";
    CupAndSaucerFill => "cup.and.saucer.fill", "<path d=\"M2.25 4.25h9.25v3.85a4.15 4.15 0 0 1-4.15 4.15h-.95a4.15 4.15 0 0 1-4.15-4.15Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M11.5 5.5h.85a1.75 1.75 0 0 1 0 3.5h-1.1M1.25 14.25h13\" stroke-width=\"1.3\"/>";
    LeafFill => "leaf.fill", "<path d=\"M14.25 1.75C6.75 1.75 2.5 4.6 2.5 9.2c0 1.25.35 2.3.95 3.1C5.1 9.2 7.6 7.1 10.6 5.8 7.8 7.6 5.6 9.85 4.3 13.1c.9.65 2 .95 3.35.95 4.75 0 6.6-4.4 6.6-12.3Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M4.3 13.1 2.2 14.6\" stroke-width=\"1.3\"/>";
    PawprintFill => "pawprint.fill", "<ellipse cx=\"2.9\" cy=\"7.5\" rx=\"1.45\" ry=\"1.85\" transform=\"rotate(-20 2.9 7.5)\" fill=\"#000\" stroke=\"none\"/><ellipse cx=\"5.7\" cy=\"3.9\" rx=\"1.5\" ry=\"1.95\" transform=\"rotate(-8 5.7 3.9)\" fill=\"#000\" stroke=\"none\"/><ellipse cx=\"10.3\" cy=\"3.9\" rx=\"1.5\" ry=\"1.95\" transform=\"rotate(8 10.3 3.9)\" fill=\"#000\" stroke=\"none\"/><ellipse cx=\"13.1\" cy=\"7.5\" rx=\"1.45\" ry=\"1.85\" transform=\"rotate(20 13.1 7.5)\" fill=\"#000\" stroke=\"none\"/><path d=\"M8 7.9c-2.1 0-4.5 2.75-4.5 4.6 0 1.05.8 1.65 1.85 1.65.95 0 1.65-.55 2.65-.55s1.7.55 2.65.55c1.05 0 1.85-.6 1.85-1.65 0-1.85-2.4-4.6-4.5-4.6Z\" fill=\"#000\" stroke=\"none\"/>";
    HeartFill => "heart.fill", "<path d=\"M8 14C4.4 11.7 1.25 9.1 1.25 5.85A3.2 3.2 0 0 1 4.45 2.6c1.5 0 2.75.8 3.55 2 .8-1.2 2.05-2 3.55-2a3.2 3.2 0 0 1 3.2 3.25C14.75 9.1 11.6 11.7 8 14Z\" fill=\"#000\" stroke=\"none\"/>";
    MoonStarsFill => "moon.stars.fill", "<path d=\"M12.6 10.1A5.6 5.6 0 0 1 5.9 3.4a5.85 5.85 0 1 0 6.7 6.7Z\" fill=\"#000\" stroke-width=\"1\"/><path d=\"M11.6 1.25l.5 1.2 1.2.5-1.2.5-.5 1.2-.5-1.2-1.2-.5 1.2-.5ZM14.2 5.25l.35.85.85.35-.85.35-.35.85-.35-.85-.85-.35.85-.35Z\" fill=\"#000\" stroke-width=\"1\"/>";
    Building2Fill => "building.2.fill", "<path fill-rule=\"evenodd\" d=\"M2.75 1.5h5.5a1 1 0 0 1 1 1v12H1.75v-11.5a1.5 1.5 0 0 1 1-1.5ZM3.5 3.5v1.5H5V3.5ZM6 3.5v1.5h1.5V3.5ZM3.5 6.25v1.5H5v-1.5ZM6 6.25v1.5h1.5v-1.5ZM3.5 9v1.5H5V9ZM6 9v1.5h1.5V9ZM4.6 12v2.5h1.8V12ZM10.25 5.5h3a1 1 0 0 1 1 1v8h-4ZM11.1 7.5v1.4h1.4V7.5ZM11.1 10.1v1.4h1.4v-1.4Z\" fill=\"#000\" stroke=\"none\"/>";
    ServerRack => "server.rack", "<rect x=\"1.75\" y=\"1.75\" width=\"12.5\" height=\"3.5\" rx=\"1\"/><rect x=\"1.75\" y=\"6.25\" width=\"12.5\" height=\"3.5\" rx=\"1\"/><rect x=\"1.75\" y=\"10.75\" width=\"12.5\" height=\"3.5\" rx=\"1\"/><path d=\"M4 3.5h.01M4 8h.01M4 12.5h.01M9.5 3.5h2.5M9.5 8h2.5M9.5 12.5h2.5\" stroke-width=\"1.2\"/>";
    FlaskFill => "flask.fill", "<path d=\"M6.35 2h3.3v4.5l3.9 6.4c.5.8-.1 1.85-1.05 1.85h-9c-.95 0-1.55-1.05-1.05-1.85l3.9-6.4Z\" fill=\"#000\" stroke-width=\"1\"/><path d=\"M5.25 1.5h5.5\" stroke-width=\"1.3\"/>";
    LightbulbFill => "lightbulb.fill", "<path d=\"M8 1.25A4.75 4.75 0 0 0 5.2 9.85c.5.4.8.95.8 1.5v.15h4v-.15c0-.55.3-1.1.8-1.5A4.75 4.75 0 0 0 8 1.25Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M6.1 12.9h3.8M6.75 14.6h2.5\" stroke-width=\"1.2\"/>";
    NewspaperFill => "newspaper.fill", "<path fill-rule=\"evenodd\" d=\"M4.5 1.75h9A1.5 1.5 0 0 1 15 3.25v9.5a1.5 1.5 0 0 1-1.5 1.5H3.5a2.5 2.5 0 0 0 1-2V1.75ZM6.25 3.75v3h3.25v-3ZM10.5 3.75v1H13v-1ZM10.5 5.75v1H13v-1ZM6.25 8.25v1H13v-1ZM6.25 10.5v1H13v-1Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M1 6.25h2.25v6a1.15 1.15 0 0 1-2.25 0Z\" fill=\"#000\" stroke=\"none\"/>";
    FilmFill => "film.fill", "<path fill-rule=\"evenodd\" d=\"M2.5 1.75h11A1.5 1.5 0 0 1 15 3.25v9.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 12.75v-9.5A1.5 1.5 0 0 1 2.5 1.75ZM2.25 3.1v1.2h1.2V3.1ZM2.25 5.6v1.2h1.2V5.6ZM2.25 8.1v1.2h1.2V8.1ZM2.25 10.6v1.2h1.2v-1.2ZM12.55 3.1v1.2h1.2V3.1ZM12.55 5.6v1.2h1.2V5.6ZM12.55 8.1v1.2h1.2V8.1ZM12.55 10.6v1.2h1.2v-1.2ZM4.75 3v4.4h6.5V3ZM4.75 8.6V13h6.5V8.6Z\" fill=\"#000\" stroke=\"none\"/>";
    Headphones => "headphones", "<path d=\"M2.25 11.25V8.25a5.75 5.75 0 0 1 11.5 0v3\"/><rect x=\"1\" y=\"8.75\" width=\"3.75\" height=\"5.75\" rx=\"1.4\" fill=\"#000\" stroke=\"none\"/><rect x=\"11.25\" y=\"8.75\" width=\"3.75\" height=\"5.75\" rx=\"1.4\" fill=\"#000\" stroke=\"none\"/>";
    SportscourtFill => "sportscourt.fill", "<defs><mask id=\"s\"><rect width=\"16\" height=\"16\" fill=\"#fff\" stroke=\"none\"/><path d=\"M8 3v10M1 5.9h2.35v4.2H1M15 5.9h-2.35v4.2H15\" stroke=\"#000\" stroke-width=\"1\"/><circle cx=\"8\" cy=\"8\" r=\"1.85\" stroke=\"#000\" stroke-width=\"1\"/></mask></defs><rect x=\"1\" y=\"3\" width=\"14\" height=\"10\" rx=\"1.6\" fill=\"#000\" stroke=\"none\" mask=\"url(#s)\"/>";
    Bicycle => "bicycle", "<circle cx=\"3.6\" cy=\"10.4\" r=\"2.7\" stroke-width=\"1.2\"/><circle cx=\"12.4\" cy=\"10.4\" r=\"2.7\" stroke-width=\"1.2\"/><path d=\"M3.6 10.4 5.9 5.6h4.8l1.7 4.8M5.9 5.6l2.4 4.8H3.6M8.3 10.4l2.4-4.8M5.1 3.75h1.9M10.7 5.6l-.5-1.85h1.6\" stroke-width=\"1.2\"/>";
    ForkKnife => "fork.knife", "<path d=\"M3.25 1.5v3.75a1.75 1.75 0 0 0 3.5 0V1.5M5 1.5v13\" stroke-width=\"1.3\"/><path d=\"M11.75 14.5V1.5C10.2 2.25 9.4 4.1 9.4 6.5v2.75h2.35\" stroke-width=\"1.3\"/><path d=\"M11.75 1.5C10.2 2.25 9.4 4.1 9.4 6.5v2.75h2.35Z\" fill=\"#000\" stroke=\"none\"/>";
    GiftFill => "gift.fill", "<path d=\"M2.25 4.9h5.2v3H1.5V5.65a.75.75 0 0 1 .75-.75ZM8.55 4.9h5.2a.75.75 0 0 1 .75.75V7.9H8.55ZM2.5 9h4.95v5.25H3.25a.75.75 0 0 1-.75-.75ZM8.55 9h4.95v4.5a.75.75 0 0 1-.75.75h-4.2Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M8 4.75C7.1 2.75 4.85 1.7 4.1 2.95S5.6 4.75 8 4.75c2.4 0 4.65-.55 3.9-1.8S8.9 2.75 8 4.75Z\" stroke-width=\"1.15\"/>";
    ChartLineUptrend => "chart.line.uptrend.xyaxis", "<path d=\"M1.75 1.75v12.5h12.5\" stroke-width=\"1.3\"/><path d=\"M4.25 11.25 7.1 7.75l2.3 2.1L13.5 4.6M10.9 4.5h2.7v2.7\" stroke-width=\"1.3\"/>";
    EnvelopeFill => "envelope.fill", "<defs><mask id=\"e\"><rect width=\"16\" height=\"16\" fill=\"#fff\" stroke=\"none\"/><path d=\"M1.6 4.2 8 9.1l6.4-4.9\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/></mask></defs><rect x=\"1\" y=\"2.75\" width=\"14\" height=\"10.5\" rx=\"1.75\" fill=\"#000\" stroke=\"none\" mask=\"url(#e)\"/>";
    BubblesFill => "bubble.left.and.bubble.right.fill", "<path d=\"M3 1.5h6.25a2 2 0 0 1 2 2v3.75a2 2 0 0 1-2 2H5.6L3 11.4V9.25a2 2 0 0 1-2-2V3.5a2 2 0 0 1 2-2Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M12.35 4.9h.65a2 2 0 0 1 2 2v3.75a2 2 0 0 1-2 2v2.15l-2.6-2.15H7a2 2 0 0 1-1.95-1.55h4.2a3.1 3.1 0 0 0 3.1-3.1Z\" fill=\"#000\" stroke=\"none\"/>";
    Calendar => "calendar", "<rect x=\"1.75\" y=\"2.5\" width=\"12.5\" height=\"11.75\" rx=\"2\" stroke-width=\"1.2\"/><path d=\"M3.75 2.5h8.5a2 2 0 0 1 2 2v1.75H1.75V4.5a2 2 0 0 1 2-2Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M4.75 8.75h.01M8 8.75h.01M11.25 8.75h.01M4.75 11.5h.01M8 11.5h.01M11.25 11.5h.01\" stroke-width=\"1.6\"/>";
    Mountain2Fill => "mountain.2.fill", "<path d=\"M1 13.75 5.4 6.2l2.1 3.35 3-5.55 4.5 9.75Z\" fill=\"#000\" stroke-width=\"1\"/>";
    BeachUmbrellaFill => "beach.umbrella.fill", "<g transform=\"rotate(25 8 8)\"><path d=\"M1.75 7.25a6.25 6.25 0 0 1 12.5 0Z\" fill=\"#000\" stroke-width=\"1\"/><path d=\"M8 7.25v7.75\" stroke-width=\"1.3\"/></g>";
    FlameFill => "flame.fill", "<path fill-rule=\"evenodd\" d=\"M8 15c-3.05 0-5.1-2.1-5.1-4.9 0-2.6 1.6-4.1 2.6-5.6.5 1 1.05 1.75 1.8 2.25.25-2.25.75-4.25 2.3-5.75.25 2.5 1.55 3.85 2.55 5.1.9 1.1 1.05 2.3 1.05 3.55C13.2 12.75 11.1 15 8 15ZM8 13.55c-1.2 0-1.95-.85-1.95-1.95 0-1.25.95-2.05 1.95-3.55.85 1.5 1.95 2.3 1.95 3.55 0 1.1-.75 1.95-1.95 1.95Z\" fill=\"#000\" stroke=\"none\"/>";
    BoltFill => "bolt.fill", "<path d=\"M9.5 1.25 3.1 9.1h4.35l-.95 5.65 6.4-7.85H8.55Z\" fill=\"#000\" stroke-width=\"1\"/>";
    StarFill => "star.fill", "<path d=\"M8 1.75l1.9 3.9 4.3.6-3.1 3 .75 4.25L8 11.5l-3.85 2 .75-4.25-3.1-3 4.3-.6Z\" fill=\"#000\"/>";
    PersonFill => "person.fill", "<circle cx=\"8\" cy=\"4.75\" r=\"3\" fill=\"#000\" stroke=\"none\"/><path d=\"M2.5 14.5c0-3.05 2.45-5.1 5.5-5.1s5.5 2.05 5.5 5.1Z\" fill=\"#000\" stroke=\"none\"/>";
    PaintpaletteFill => "paintpalette.fill", "<path fill-rule=\"evenodd\" d=\"M8 1.25a6.75 6.75 0 1 0 0 13.5c.95 0 1.45-.65 1.45-1.4 0-.45-.2-.8-.5-1.1-.25-.3-.4-.6-.4-1 0-.8.65-1.45 1.45-1.45h1.7a3 3 0 0 0 3.05-3C14.75 4.15 11.75 1.25 8 1.25ZM4.75 5.9a1.05 1.05 0 1 0 0 2.1 1.05 1.05 0 1 0 0-2.1ZM7.65 3.5a1.05 1.05 0 1 0 0 2.1 1.05 1.05 0 1 0 0-2.1ZM10.85 4.75a1.05 1.05 0 1 0 0 2.1 1.05 1.05 0 1 0 0-2.1ZM4.6 9.2a1.05 1.05 0 1 0 0 2.1 1.05 1.05 0 1 0 0-2.1Z\" fill=\"#000\" stroke=\"none\"/>";
    FaceSmiling => "face.smiling", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M5.25 9.4c.6 1.3 1.6 1.95 2.75 1.95s2.15-.65 2.75-1.95\" stroke-width=\"1.3\"/><path d=\"M5.9 6.25v.6M10.1 6.25v.6\" stroke-width=\"1.6\"/>";
    StarSquareOnSquare => "star.square.on.square", "<rect x=\"3.75\" y=\"4.75\" width=\"10.5\" height=\"9\" rx=\"1.75\"/><path d=\"M1.75 11V3.75A1.75 1.75 0 0 1 3.5 2h7.25\"/><path d=\"M9 6.35l.71 1.93 2.05.07-1.62 1.27.56 1.98L9 10.45l-1.7 1.15.56-1.98-1.62-1.27 2.05-.07Z\" fill=\"#000\" stroke-width=\"0.6\"/>";
    Pawprint => "pawprint", "<ellipse cx=\"3\" cy=\"7.6\" rx=\"1.1\" ry=\"1.45\" transform=\"rotate(-20 3 7.6)\" stroke-width=\"1.1\"/><ellipse cx=\"5.8\" cy=\"4\" rx=\"1.15\" ry=\"1.55\" transform=\"rotate(-8 5.8 4)\" stroke-width=\"1.1\"/><ellipse cx=\"10.2\" cy=\"4\" rx=\"1.15\" ry=\"1.55\" transform=\"rotate(8 10.2 4)\" stroke-width=\"1.1\"/><ellipse cx=\"13\" cy=\"7.6\" rx=\"1.1\" ry=\"1.45\" transform=\"rotate(20 13 7.6)\" stroke-width=\"1.1\"/><path d=\"M8 8.3c-1.9 0-4 2.5-4 4.2 0 .9.7 1.45 1.6 1.45.85 0 1.5-.5 2.4-.5s1.55.5 2.4.5c.9 0 1.6-.55 1.6-1.45 0-1.7-2.1-4.2-4-4.2Z\" stroke-width=\"1.1\"/>";
    Soccerball => "soccerball", "<circle cx=\"8\" cy=\"8\" r=\"6.25\" stroke-width=\"1.2\"/><path d=\"M8 5.9l2 1.45-.77 2.35H6.77L6 7.35Z\" fill=\"#000\" stroke-width=\"0.8\"/><path d=\"M8 5.9V1.75M10 7.35l3.94-1.28M9.23 9.7l2.44 3.36M6.77 9.7l-2.44 3.36M6 7.35 2.06 6.07\" stroke-width=\"1\"/>";
    Car => "car", "<path d=\"M2 11.25V8.5a1.5 1.5 0 0 1 .9-1.4l.85-.35 1.1-2.6A1.6 1.6 0 0 1 6.3 3.25h3.4a1.6 1.6 0 0 1 1.45.9l1.1 2.6.85.35a1.5 1.5 0 0 1 .9 1.4v2.75ZM3.75 6.75h8.5\" stroke-width=\"1.3\"/><path d=\"M3.25 11.25v1.5c0 .4.35.75.75.75h.75c.4 0 .75-.35.75-.75v-1.5M10.5 11.25v1.5c0 .4.35.75.75.75H12c.4 0 .75-.35.75-.75v-1.5\" stroke-width=\"1.3\"/><path d=\"M4.6 9h.01M11.4 9h.01\" stroke-width=\"1.7\"/>";
    Lightbulb => "lightbulb", "<path d=\"M8 1.75A4.25 4.25 0 0 0 5.4 9.35c.45.35.85.95.85 1.55v.35h3.5v-.35c0-.6.4-1.2.85-1.55A4.25 4.25 0 0 0 8 1.75Z\" stroke-width=\"1.3\"/><path d=\"M6.25 13h3.5M6.9 14.6h2.2\" stroke-width=\"1.2\"/>";
    Heart => "heart", "<path d=\"M8 13.5C4.6 11.35 1.75 9 1.75 6A2.95 2.95 0 0 1 4.7 3c1.4 0 2.6.75 3.3 1.9C8.7 3.75 9.9 3 11.3 3a2.95 2.95 0 0 1 2.95 3c0 3-2.85 5.35-6.25 7.5Z\" stroke-width=\"1.3\"/>";
    Flag => "flag", "<path d=\"M3.25 14.5V2.25\" stroke-width=\"1.3\"/><path d=\"M3.25 2.75c1.6-.9 3.2-.9 4.75 0s3.15.9 4.75 0v6.5c-1.6.9-3.2.9-4.75 0s-3.15-.9-4.75 0\" stroke-width=\"1.3\"/>";
    TerminalFill => "terminal.fill", "<defs><mask id=\"t\"><rect width=\"16\" height=\"16\" fill=\"#fff\" stroke=\"none\"/><path d=\"M4.25 5.5 6.75 8l-2.5 2.5M8.25 10.5h3.75\" stroke=\"#000\" stroke-width=\"1.3\" fill=\"none\"/></mask></defs><rect x=\"1\" y=\"2.25\" width=\"14\" height=\"11.5\" rx=\"2\" fill=\"#000\" stroke=\"none\" mask=\"url(#t)\"/>";
    Alarm => "alarm", "<circle cx=\"8\" cy=\"8.75\" r=\"5.25\"/><path d=\"M8 6v2.75l1.75 1.25M1.75 3.75 3.75 1.75M14.25 3.75l-2-2M4.25 13.5l-1 1.25M11.75 13.5l1 1.25\"/>";
    Ant => "ant", "<circle cx=\"8\" cy=\"3.6\" r=\"1.45\"/><ellipse cx=\"8\" cy=\"7.15\" rx=\"1.2\" ry=\"1.45\"/><ellipse cx=\"8\" cy=\"11.6\" rx=\"2\" ry=\"2.65\"/><path d=\"M7.3 2.35 6.25 1M8.7 2.35 9.75 1M6.85 6.5 3.5 5.25M9.15 6.5l3.35-1.25M6.85 7.8 3.25 9M9.15 7.8l3.6 1.2M6.35 10.25l-2.6 2.75M9.65 10.25l2.6 2.75\" stroke-width=\"1.15\"/>";
    Archivebox => "archivebox", "<rect x=\"1.75\" y=\"2.5\" width=\"12.5\" height=\"3.25\" rx=\"1\"/><path d=\"M2.75 5.75v6.75a1.5 1.5 0 0 0 1.5 1.5h7.5a1.5 1.5 0 0 0 1.5-1.5V5.75M6.25 8.5h3.5\"/>";
    Bag => "bag", "<path d=\"M2.75 5.25h10.5l-.55 7.9a1.25 1.25 0 0 1-1.25 1.1H4.55a1.25 1.25 0 0 1-1.25-1.1Z\"/><path d=\"M5.5 7V4.25a2.5 2.5 0 0 1 5 0V7\"/>";
    Bolt => "bolt", "<path d=\"M9.5 1.25 3.1 9.1h4.35l-.95 5.65 6.4-7.85H8.55Z\"/>";
    Book => "book", "<path d=\"M8 4C6.4 2.8 4.25 2.4 1.75 2.75v9.75c2.5-.35 4.65.05 6.25 1.25 1.6-1.2 3.75-1.6 6.25-1.25V2.75C11.75 2.4 9.6 2.8 8 4Z\"/><path d=\"M8 4v9.75\"/>";
    Brain => "brain", "<path d=\"M8 3.25v10.5M8 3.25a2.1 2.1 0 0 0-3.9-.55A2.25 2.25 0 0 0 2.4 6a2.4 2.4 0 0 0 .1 4.1 2.4 2.4 0 0 0 3.25 3.1A2.1 2.1 0 0 0 8 13.75M8 3.25a2.1 2.1 0 0 1 3.9-.55A2.25 2.25 0 0 1 13.6 6a2.4 2.4 0 0 1-.1 4.1 2.4 2.4 0 0 1-3.25 3.1A2.1 2.1 0 0 1 8 13.75M4.75 6.25c1 0 1.75.6 1.75 1.5M11.25 6.25c-1 0-1.75.6-1.75 1.5M4.5 10.25c.75-.5 1.75-.4 2.25.25M11.5 10.25c-.75-.5-1.75-.4-2.25.25\" stroke-width=\"1.2\"/>";
    Briefcase => "briefcase", "<rect x=\"1.75\" y=\"4.5\" width=\"12.5\" height=\"9.25\" rx=\"1.75\"/><path d=\"M5.75 4.5V3.25a1 1 0 0 1 1-1h2.5a1 1 0 0 1 1 1V4.5M1.75 8.5h12.5\"/>";
    BubbleLeft => "bubble.left", "<path d=\"M8 2.25c3.45 0 6.25 2.25 6.25 5s-2.8 5-6.25 5c-.75 0-1.45-.1-2.1-.3L2.5 13.5l.9-2.75C2.35 9.85 1.75 8.6 1.75 7.25c0-2.75 2.8-5 6.25-5Z\"/>";
    PhotoCamera => "camera", "<path d=\"M5.75 3h4.5l1.05 1.75h1.7A1.75 1.75 0 0 1 14.75 6.5v5.75A1.75 1.75 0 0 1 13 14H3a1.75 1.75 0 0 1-1.75-1.75V6.5A1.75 1.75 0 0 1 3 4.75h1.7Z\"/><circle cx=\"8\" cy=\"9.25\" r=\"2.5\"/>";
    Cart => "cart", "<path d=\"M.9 2.25h2.15l1.9 8.5h8.1M3.6 4h10.9l-1.25 5H4.7\"/><circle cx=\"5.9\" cy=\"13.25\" r=\"1.25\" fill=\"#000\" stroke=\"none\"/><circle cx=\"11.9\" cy=\"13.25\" r=\"1.25\" fill=\"#000\" stroke=\"none\"/>";
    ChartBar => "chart.bar", "<rect x=\"1.75\" y=\"8.5\" width=\"3\" height=\"5.75\" rx=\".75\"/><rect x=\"6.5\" y=\"5\" width=\"3\" height=\"9.25\" rx=\".75\"/><rect x=\"11.25\" y=\"1.75\" width=\"3\" height=\"12.5\" rx=\".75\"/>";
    CheckCircle => "checkmark.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M5.25 8.25 7.25 10.25 10.75 6\"/>";
    Cloud => "cloud", "<path d=\"M4.25 12.75h7.5a3.25 3.25 0 0 0 .3-6.5 4.25 4.25 0 0 0-8.1 1.1 2.7 2.7 0 0 0 .3 5.4Z\"/>";
    CupAndSaucer => "cup.and.saucer", "<path d=\"M2.25 4.25h9.25v3.85a4.15 4.15 0 0 1-4.15 4.15h-.95a4.15 4.15 0 0 1-4.15-4.15Z\"/><path d=\"M11.5 5.5h.85a1.75 1.75 0 0 1 0 3.5h-1.1M1.25 14.25h13\"/>";
    DocText => "doc.text", "<path d=\"M3.75 1.75h5.25l3.25 3.25v9.25h-8.5Z\"/><path d=\"M9 1.75V5h3.25M6 8h4M6 10.25h4M6 12.5h2.5\"/>";
    DollarCircle => "dollarsign.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M10 5.9c-.4-.6-1.1-.95-2-.95-1.2 0-2 .6-2 1.45 0 2 4.05 1.1 4.05 3.25 0 .9-.85 1.55-2.05 1.55-.95 0-1.75-.4-2.15-1.05M8 3.9v1.05M8 11.05v1.05\" stroke-width=\"1.2\"/>";
    Envelope => "envelope", "<rect x=\"1.75\" y=\"3.25\" width=\"12.5\" height=\"9.5\" rx=\"1.75\"/><path d=\"M2.4 4.4 8 8.75l5.6-4.35\"/>";
    Film => "film", "<rect x=\"1.75\" y=\"1.75\" width=\"12.5\" height=\"12.5\" rx=\"1.75\"/><path d=\"M4.75 1.75v12.5M11.25 1.75v12.5M4.75 8h6.5M1.75 5h3M1.75 11h3M11.25 5h3M11.25 11h3\" stroke-width=\"1.2\"/>";
    Flame => "flame", "<path d=\"M8 14.5c-2.85 0-4.75-1.95-4.75-4.55 0-2.4 1.5-3.8 2.4-5.2.45.95 1 1.6 1.7 2.1.25-2.1.7-3.95 2.15-5.35.25 2.3 1.45 3.6 2.35 4.75.85 1 1 2.15 1 3.3 0 2.85-1.95 4.95-4.85 4.95Z\"/><path d=\"M8 12.75c-1 0-1.6-.7-1.6-1.6 0-1 .8-1.7 1.6-2.9.7 1.2 1.6 1.9 1.6 2.9 0 .9-.6 1.6-1.6 1.6Z\" stroke-width=\"1.1\"/>";
    Gamecontroller => "gamecontroller", "<g transform=\"matrix(.9 0 0 .9 .8 .8)\"><path d=\"M4.6 3.75h6.8c1.9 0 2.95 1.2 3.35 3.2l.7 3.6c.3 1.55-.45 2.7-1.75 2.7-.95 0-1.55-.55-2.05-1.3l-.7-1.05H5.05l-.7 1.05c-.5.75-1.1 1.3-2.05 1.3C1 13.25.25 12.1.55 10.55l.7-3.6c.4-2 1.45-3.2 3.35-3.2Z\" stroke-width=\"1.5\"/></g><path d=\"M4.95 6.6v2.5M3.7 7.85h2.5\" stroke-width=\"1.2\"/><circle cx=\"11\" cy=\"7\" r=\".75\" fill=\"#000\" stroke=\"none\"/><circle cx=\"12.3\" cy=\"8.55\" r=\".75\" fill=\"#000\" stroke=\"none\"/>";
    Gift => "gift", "<rect x=\"1.75\" y=\"5\" width=\"12.5\" height=\"3\" rx=\".75\"/><path d=\"M2.75 8v5.25a1 1 0 0 0 1 1h8.5a1 1 0 0 0 1-1V8M8 5v9.25M8 5C7.1 3 4.85 1.95 4.1 3.2S5.6 5 8 5c2.4 0 4.65-.55 3.9-1.8S8.9 3 8 5Z\"/>";
    Graduationcap => "graduationcap", "<path d=\"M8 2.5 1 5.9l7 3.4 7-3.4Z\"/><path d=\"M3.6 7.55v3.7c0 1.15 1.95 2.4 4.4 2.4s4.4-1.25 4.4-2.4v-3.7M14.75 6.25v4.25\"/>";
    Hammer => "hammer", "<path d=\"M14.4 5.6 10.7 1.9c-1.4-.9-3.6-.9-5.4.4l1.4 1-1.3 1.3 3.3 3.3 1.4-1.4 1.8 1.6Z\" stroke-width=\"1.3\"/><path d=\"M7.05 6.25 2.1 11.3a1.25 1.25 0 0 0 1.75 1.75l4.9-5.05\" stroke-width=\"1.3\"/>";
    House => "house", "<path d=\"M1.75 7.5 8 2l6.25 5.5M3.5 6.25v7a.75.75 0 0 0 .75.75h2.5v-3.75h2.5V14h2.5a.75.75 0 0 0 .75-.75v-7\"/>";
    Leaf => "leaf", "<path d=\"M14 2C6.9 2 2.75 4.75 2.75 9.1c0 2.85 1.95 4.65 4.85 4.65C12.1 13.75 14 9.5 14 2Z\"/><path d=\"M1.75 14.5C4.1 10.4 7.25 7.4 10.5 5.75\"/>";
    ListBullet => "list.bullet", "<path d=\"M6 4h8.25M6 8h8.25M6 12h8.25\"/><circle cx=\"2.75\" cy=\"4\" r=\"1.05\" fill=\"#000\" stroke=\"none\"/><circle cx=\"2.75\" cy=\"8\" r=\"1.05\" fill=\"#000\" stroke=\"none\"/><circle cx=\"2.75\" cy=\"12\" r=\"1.05\" fill=\"#000\" stroke=\"none\"/>";
    Map => "map", "<path d=\"M1.75 3.75 5.75 2.25l4.5 1.5 4-1.5v10l-4 1.5-4.5-1.5-4 1.5Z\"/><path d=\"M5.75 2.25v10M10.25 3.75v10\"/>";
    Newspaper => "newspaper", "<path d=\"M4.5 2h8.75a1.5 1.5 0 0 1 1.5 1.5v9.25a1.5 1.5 0 0 1-1.5 1.5H3\"/><path d=\"M4.5 2v10.25a2 2 0 0 1-4 0v-6h4\"/><path d=\"M7 4.75h2.5v2.25H7ZM11.25 4.75h1.25M11.25 7h1.25M7 9.5h5.5M7 11.75h5.5\" stroke-width=\"1.2\"/>";
    Paintbrush => "paintbrush", "<path d=\"M13.6 1.6c.5-.4 1.2.3.8.8L9.5 8.5 7.5 6.5Z\"/><path d=\"M6.4 7.6c-1.5 0-2.7 1.15-2.7 2.75 0 1.3-.7 2.2-1.95 2.85 3.35 1 6.65-.15 7-2.7.2-1.45-.85-2.9-2.35-2.9Z\"/>";
    Phone => "phone", "<path d=\"M5.15 1.95 6.5 4.8a1 1 0 0 1-.25 1.15L5.15 6.95a8.6 8.6 0 0 0 3.9 3.9l1-1.1a1 1 0 0 1 1.15-.25l2.85 1.35a1 1 0 0 1 .55 1.1l-.35 1.55a1.45 1.45 0 0 1-1.55 1.1C7.1 14.05 1.95 8.9 1.45 3.3a1.45 1.45 0 0 1 1.1-1.55L4.05 1.4a1 1 0 0 1 1.1.55Z\"/>";
    Compass => "safari", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M11 5 9.25 9.25 5 11l1.75-4.25Z\"/><path d=\"M11 5 6.75 6.75l2.5 2.5Z\" fill=\"#000\"/>";
    Shippingbox => "shippingbox", "<path d=\"M8 1.5 14 4.5v7L8 14.5 2 11.5v-7Z\"/><path d=\"M2 4.5l6 3 6-3M8 7.5v7M5 3l6 3\"/>";
    Snowflake => "snowflake", "<g><path d=\"M8 1.5v13M6.4 2.6 8 4l1.6-1.4M6.4 13.4 8 12l1.6 1.4\" stroke-width=\"1.25\"/></g><g transform=\"rotate(60 8 8)\"><path d=\"M8 1.5v13M6.4 2.6 8 4l1.6-1.4M6.4 13.4 8 12l1.6 1.4\" stroke-width=\"1.25\"/></g><g transform=\"rotate(120 8 8)\"><path d=\"M8 1.5v13M6.4 2.6 8 4l1.6-1.4M6.4 13.4 8 12l1.6 1.4\" stroke-width=\"1.25\"/></g>";
    Sportscourt => "sportscourt", "<rect x=\"1.25\" y=\"3\" width=\"13.5\" height=\"10\" rx=\"1.6\"/><path d=\"M8 3v10M1.25 5.9h2.35v4.2H1.25M14.75 5.9h-2.35v4.2h2.35\" stroke-width=\"1.1\"/><circle cx=\"8\" cy=\"8\" r=\"1.85\" stroke-width=\"1.1\"/>";
    Tag => "tag", "<path d=\"M1.75 2.75v4.6c0 .4.15.8.45 1.05l6.1 6.1a1.5 1.5 0 0 0 2.1 0l4.1-4.1a1.5 1.5 0 0 0 0-2.1l-6.1-6.1a1.5 1.5 0 0 0-1.05-.45h-4.6a1 1 0 0 0-1 1Z\"/><circle cx=\"4.75\" cy=\"4.75\" r=\"1.1\" fill=\"#000\" stroke=\"none\"/>";
    Target => "target", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><circle cx=\"8\" cy=\"8\" r=\"3.4\"/><circle cx=\"8\" cy=\"8\" r=\"1.1\" fill=\"#000\" stroke=\"none\"/>";
    Testtube => "testtube.2", "<path d=\"M3.25 2v9.25a1.75 1.75 0 0 0 3.5 0V2M9.25 2v9.25a1.75 1.75 0 0 0 3.5 0V2M2.25 2h5.5M8.25 2h5.5M3.25 7.5h3.5M9.25 5.75h3.5\"/>";
    Tree => "tree", "<path d=\"M8 1.5a3.25 3.25 0 0 0-3.15 2.45A3.1 3.1 0 0 0 4.5 10.2h7a3.1 3.1 0 0 0-.35-6.25A3.25 3.25 0 0 0 8 1.5Z\"/><path d=\"M8 14.5V7.25M8 10.25 6 8.5M8 9.25l1.75-1.5\"/>";
    Trophy => "trophy", "<path d=\"M4.25 2h7.5v3.75a3.75 3.75 0 0 1-7.5 0Z\"/><path d=\"M4.25 3.25h-1.5v.75a2.75 2.75 0 0 0 2.1 2.65M11.75 3.25h1.5v.75a2.75 2.75 0 0 1-2.1 2.65M8 9.5v2.25M5.25 14.25h5.5M6.25 14.25l.4-2.5h2.7l.4 2.5\"/>";
    WrenchAndScrewdriver => "wrench.and.screwdriver", "<path d=\"M10.9 1.9a3.1 3.1 0 0 0-3.8 4l-4.6 4.6a1.4 1.4 0 0 0 2 2l4.6-4.6a3.1 3.1 0 0 0 4-3.8l-1.8 1.8-1.6-.4-.4-1.6Z\" stroke-width=\"1.25\"/><path d=\"M2.25 2.25l.9-.4 4.1 4.1M9.6 8.4l4.1 4.1a1.1 1.1 0 0 1-1.55 1.55L8.05 9.95\" stroke-width=\"1.25\"/>";
    ExitRectangle => "rectangle.portrait.and.arrow.right", "<path d=\"M9 4V3a1.5 1.5 0 0 0-1.5-1.5H3A1.5 1.5 0 0 0 1.5 3v10A1.5 1.5 0 0 0 3 14.5h4.5A1.5 1.5 0 0 0 9 13v-1M6 8h8.5M11.5 5l3 3-3 3\"/>";
    Save => "square.and.arrow.down", "<path d=\"M2.25 6.5v6a1.75 1.75 0 0 0 1.75 1.75h8a1.75 1.75 0 0 0 1.75-1.75v-6M8 1.5v8.75M4.75 7 8 10.25 11.25 7\"/>";
    SaveCopy => "square.and.arrow.down.on.square", "<path d=\"M1.5 10V3a1.5 1.5 0 0 1 1.5-1.5h4M4.5 7v6a1.5 1.5 0 0 0 1.5 1.5h7a1.5 1.5 0 0 0 1.5-1.5V7M9.5 2v8.5M7 8l2.5 2.5L12 8\"/>";
    Translate => "translate", "<path d=\"M1.5 4h8M5.5 1.75V4M8 4Q7 9 1.75 11.75M3.5 6.25q1.25 2.5 3.5 4M8.25 14.25 11.5 6l3.25 8.25M9.5 11.5h4\"/>";
    Windows => "rectangle.on.rectangle", "<path d=\"M1.25 9.75V3.5a1.5 1.5 0 0 1 1.5-1.5h7.5a1.5 1.5 0 0 1 1.5 1.5\"/><rect x=\"4.25\" y=\"5.25\" width=\"10.5\" height=\"8.75\" rx=\"1.5\"/>";
    ShareWindow => "rectangle.inset.filled.on.rectangle", "<path d=\"M1.25 9.75V3.5a1.5 1.5 0 0 1 1.5-1.5h7.5a1.5 1.5 0 0 1 1.5 1.5\"/><rect x=\"4.25\" y=\"5.25\" width=\"10.5\" height=\"8.75\" rx=\"1.5\"/><rect x=\"6.25\" y=\"7.25\" width=\"6.5\" height=\"4.75\" rx=\"0.65\" fill=\"#000\" stroke=\"none\"/>";
    AddWindow => "plus.rectangle.on.rectangle", "<path d=\"M1.25 9.75V3.5a1.5 1.5 0 0 1 1.5-1.5h7.5a1.5 1.5 0 0 1 1.5 1.5\"/><rect x=\"4.25\" y=\"5.25\" width=\"10.5\" height=\"8.75\" rx=\"1.5\"/><path d=\"M7.5 9.5h4M9.5 7.5v4\"/>";
    WindowOverlay => "macwindow.on.rectangle", "<path d=\"M1.25 9.75V3.5a1.5 1.5 0 0 1 1.5-1.5h7.5a1.5 1.5 0 0 1 1.5 1.5\"/><rect x=\"4.25\" y=\"5.25\" width=\"10.5\" height=\"8.75\" rx=\"1.5\"/><path d=\"M4.25 8.25h10.5\"/>";
    SplitThree => "rectangle.split.3x1", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M6 2.75v10.5M10 2.75v10.5\"/>";
    Unsplit => "rectangle.split.2x1.slash", "<path d=\"M1.5 1.5l13 13M5.75 2.75h6.5a2 2 0 0 1 2 2v6M10.25 13.25h-6.5a2 2 0 0 1-2-2v-6M8 2.75v2.5M8 10.75v2.5\"/>";
    InsetRight => "rectangle.righthalf.inset.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"8\" y=\"4.75\" width=\"4.25\" height=\"6.5\" rx=\"0.75\" fill=\"#000\" stroke=\"none\"/>";
    InsetBottom => "rectangle.bottomhalf.inset.filled", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"3.75\" y=\"8\" width=\"8.5\" height=\"3.25\" rx=\"0.75\" fill=\"#000\" stroke=\"none\"/>";
    MoveSplitLeft => "rectangle.lefthalf.inset.filled.arrow.left", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"3.5\" y=\"4.75\" width=\"3\" height=\"6.5\" rx=\"0.75\" fill=\"#000\" stroke=\"none\"/><path d=\"M12.25 8H8.5M10.5 6l-2 2 2 2\"/>";
    MoveSplitRight => "rectangle.righthalf.inset.filled.arrow.right", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"9.5\" y=\"4.75\" width=\"3\" height=\"6.5\" rx=\"0.75\" fill=\"#000\" stroke=\"none\"/><path d=\"M3.75 8H7.5M5.5 6l2 2-2 2\"/>";
    RectangleStack => "rectangle.stack", "<rect x=\"1.75\" y=\"6.75\" width=\"12.5\" height=\"7.5\" rx=\"1.5\"/><path d=\"M3.25 4.25h9.5M5 1.75h6\"/>";
    SquareStack => "square.stack", "<rect x=\"3.25\" y=\"5\" width=\"9.5\" height=\"9.5\" rx=\"2\"/><path d=\"M4.25 2.75h7.5M5.75 1h4.5\"/>";
    WindowGroup => "rectangle.3.group", "<rect x=\"1.5\" y=\"2.5\" width=\"5\" height=\"11\" rx=\"1\"/><rect x=\"9\" y=\"2.5\" width=\"5.5\" height=\"4.25\" rx=\"1\"/><rect x=\"9\" y=\"9.25\" width=\"5.5\" height=\"4.25\" rx=\"1\"/>";
    Dock => "dock.rectangle", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><rect x=\"4.25\" y=\"9\" width=\"7.5\" height=\"2.5\" rx=\"1\" fill=\"#000\" stroke=\"none\"/>";
    App => "app", "<rect x=\"1.75\" y=\"1.75\" width=\"12.5\" height=\"12.5\" rx=\"3.25\"/>";
    AppBadge => "app.badge", "<path d=\"M7.5 1.75h-2.5A3.25 3.25 0 0 0 1.75 5v6A3.25 3.25 0 0 0 5 14.25h6A3.25 3.25 0 0 0 14.25 11V8.5\"/><circle cx=\"12.25\" cy=\"3.75\" r=\"2.75\" fill=\"#000\" stroke=\"none\"/>";
    ArrowUpForward => "arrow.up.forward", "<path d=\"M3.75 12.25 12.25 3.75M5.5 3.75h6.75v6.75\"/>";
    OpenApp => "arrow.up.forward.app", "<rect x=\"1.75\" y=\"1.75\" width=\"12.5\" height=\"12.5\" rx=\"3.25\"/><path d=\"M5.5 10.5l5-5M5.75 5.5h4.75v4.75\"/>";
    MoveTo => "arrow.up.forward.square", "<rect x=\"2\" y=\"2\" width=\"12\" height=\"12\" rx=\"2\"/><path d=\"M5.5 10.5l5-5M5.75 5.5h4.75v4.75\"/>";
    XMarkSquare => "xmark.square", "<rect x=\"2\" y=\"2\" width=\"12\" height=\"12\" rx=\"2\"/><path d=\"M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5\"/>";
    Circle => "circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/>";
    XMarkCircle => "xmark.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5\"/>";
    XMarkCircleFill => "xmark.circle.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5\"/></mask></defs><g mask=\"url(#c)\"><circle cx=\"8\" cy=\"8\" r=\"6.75\" fill=\"#000\" stroke=\"none\"/></g>";
    MinusCircle => "minus.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M5 8h6\"/>";
    EllipsisCircle => "ellipsis.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><circle cx=\"4.75\" cy=\"8\" r=\"0.9\" fill=\"#000\" stroke=\"none\"/><circle cx=\"8\" cy=\"8\" r=\"0.9\" fill=\"#000\" stroke=\"none\"/><circle cx=\"11.25\" cy=\"8\" r=\"0.9\" fill=\"#000\" stroke=\"none\"/>";
    ArrowRightCircle => "arrow.right.circle", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M4.75 8h6.5M8.5 5.25 11.25 8 8.5 10.75\"/>";
    UndoCircleFill => "arrow.uturn.backward.circle.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M7.25 4.75 4.75 7.25l2.5 2.5M4.75 7.25h4a2.5 2.5 0 0 1 2.5 2.5v1.5\"/></mask></defs><g mask=\"url(#c)\"><circle cx=\"8\" cy=\"8\" r=\"6.75\" fill=\"#000\" stroke=\"none\"/></g>";
    CheckSealFill => "checkmark.seal.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M5 8.25 7.1 10.35 11 6\"/></mask></defs><g mask=\"url(#c)\"><path d=\"M8 1 10 2.25 12.5 2.5 13 5 15 7 14 9.25 14 11.75 11.5 12.5 10 14.75 8 14 6 14.75 4.5 12.5 2 11.75 2 9.25 1 7 3 5 3.5 2.5 6 2.25Z\" fill=\"#000\" stroke=\"none\"/></g>";
    CheckShield => "checkmark.shield", "<path d=\"M8 1.75 13 3.75v3.9c0 3.15-2.1 5.6-5 6.6-2.9-1-5-3.45-5-6.6v-3.9Z\"/><path d=\"M5 8.25 7.1 10.35 11 6\"/>";
    CheckShieldFill => "checkmark.shield.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M5 8.25 7.1 10.35 11 6\"/></mask></defs><g mask=\"url(#c)\"><path d=\"M8 1.75 13 3.75v3.9c0 3.15-2.1 5.6-5 6.6-2.9-1-5-3.45-5-6.6v-3.9Z\" fill=\"#000\"/></g>";
    PlayCircleFill => "play.circle.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M6.5 5 11.5 8 6.5 11Z\" fill=\"#000\" stroke=\"none\"/></mask></defs><g mask=\"url(#c)\"><circle cx=\"8\" cy=\"8\" r=\"6.75\" fill=\"#000\" stroke=\"none\"/></g>";
    PlayRectangle => "play.rectangle", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M6.5 5 11.5 8 6.5 11Z\" fill=\"#000\" stroke=\"none\"/>";
    PlayRectangleFill => "play.rectangle.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><path d=\"M6.5 5 11.5 8 6.5 11Z\" fill=\"#000\" stroke=\"none\"/></mask></defs><g mask=\"url(#c)\"><rect x=\"1\" y=\"2\" width=\"14\" height=\"12\" rx=\"2.5\" fill=\"#000\" stroke=\"none\"/></g>";
    Reset => "arrow.counterclockwise", "<path d=\"M2.5 6A5.75 5.75 0 1 1 2.5 10M2.5 2.25V6h3.75\"/>";
    PullRequest => "arrow.triangle.pull", "<circle cx=\"3\" cy=\"3\" r=\"1.6\"/><circle cx=\"3\" cy=\"13\" r=\"1.6\"/><circle cx=\"13\" cy=\"13\" r=\"1.6\"/><path d=\"M3 4.6v6.8M13 11.4V6a2.5 2.5 0 0 0-2.5-2.5H7.25M9.5 1.25 7.25 3.5 9.5 5.75\"/>";
    FolderBadgeMinus => "folder.badge.minus", "<path d=\"M8.5 13.25H3.25a1.5 1.5 0 0 1-1.5-1.5v-7.5a1.5 1.5 0 0 1 1.5-1.5h3l1.5 1.75h5a1.5 1.5 0 0 1 1.5 1.5v3.5M10.5 12.5h4\"/>";
    CalendarBadgePlus => "calendar.badge.plus", "<path d=\"M8.5 13.75h-5A1.75 1.75 0 0 1 1.75 12V4.75A1.75 1.75 0 0 1 3.5 3h9a1.75 1.75 0 0 1 1.75 1.75V8M5 1.5v3M11 1.5v3M1.75 6.5h12.5M12.25 10v4.5M10 12.25h4.5\"/>";
    DownloadDoc => "arrow.down.doc", "<path d=\"M9 1.5H4.5A1.5 1.5 0 0 0 3 3v10a1.5 1.5 0 0 0 1.5 1.5h7A1.5 1.5 0 0 0 13 13V5.5ZM9 1.5v4h4\"/><path d=\"M7.75 6.75v5M5.75 9.75l2 2 2-2\"/>";
    ZippedDoc => "doc.zipper", "<path d=\"M9 1.5H4.5A1.5 1.5 0 0 0 3 3v10a1.5 1.5 0 0 0 1.5 1.5h7A1.5 1.5 0 0 0 13 13V5.5ZM9 1.5v4h4\"/><path d=\"M6 2v1M7 4.5v1M6 7v1\"/><rect x=\"5.75\" y=\"10\" width=\"2\" height=\"2\" rx=\"0.5\"/>";
    LockDoc => "lock.doc", "<path d=\"M9 1.5H4.5A1.5 1.5 0 0 0 3 3v10a1.5 1.5 0 0 0 1.5 1.5h7A1.5 1.5 0 0 0 13 13V5.5ZM9 1.5v4h4\"/><rect x=\"5.75\" y=\"9\" width=\"4.5\" height=\"3\" rx=\"0.65\"/><path d=\"M6.75 9v-.75a1.25 1.25 0 0 1 2.5 0V9\"/>";
    LockShield => "lock.shield", "<path d=\"M8 1.75 13 3.75v3.9c0 3.15-2.1 5.6-5 6.6-2.9-1-5-3.45-5-6.6v-3.9Z\"/><rect x=\"5.75\" y=\"7.5\" width=\"4.5\" height=\"3.5\" rx=\"0.8\"/><path d=\"M6.75 7.5V6.25a1.25 1.25 0 0 1 2.5 0V7.5\"/>";
    DocClipboard => "doc.on.clipboard", "<rect x=\"4.5\" y=\"1.5\" width=\"5\" height=\"2.75\" rx=\"1\"/><path d=\"M4.5 2.75H3a1 1 0 0 0-1 1V13a1 1 0 0 0 1 1h2M9.5 2.75H11a1 1 0 0 1 1 1v.75\"/><rect x=\"7.25\" y=\"6.5\" width=\"6.75\" height=\"8\" rx=\"1\"/><path d=\"M9.5 9.25h2.25M9.5 11.75h1.5\"/>";
    Paperclip => "paperclip", "<path d=\"M12.5 7.25 6.75 13A3.5 3.5 0 0 1 1.8 8.05l6.1-6.1a2.4 2.4 0 0 1 3.4 3.4L5.25 11.4a1.25 1.25 0 0 1-1.77-1.77L9 4.1\"/>";
    Printer => "printer", "<rect x=\"4\" y=\"9\" width=\"8\" height=\"5.25\" rx=\"0.5\"/><path d=\"M4 11.5H2.75A1.5 1.5 0 0 1 1.25 10V6.75a1.5 1.5 0 0 1 1.5-1.5h10.5a1.5 1.5 0 0 1 1.5 1.5V10a1.5 1.5 0 0 1-1.5 1.5H12M4 5.25v-3.5h8v3.5M6.5 11.5h3\"/>";
    Power => "power", "<path d=\"M8 1.5V8M4.5 3.75a5.75 5.75 0 1 0 7 0\"/>";
    WandStars => "wand.and.stars", "<path d=\"M1.5 3.5l2-2L14 12l-2 2ZM5 7l2-2M11.5 1.5v4M9.5 3.5h4M3.5 10v4M1.5 12h4\"/>";
    CloudWarning => "exclamationmark.icloud", "<path d=\"M4 13h8a3 3 0 0 0 .25-6 4.5 4.5 0 0 0-8.75-.75A3.4 3.4 0 0 0 4 13Z\"/><path d=\"M8 5.5v2.75M8 10.5v.1\"/>";
    CloudDownload => "icloud.and.arrow.down", "<path d=\"M5 12.25H4A3 3 0 0 1 3.75 6a4.35 4.35 0 0 1 8.5.5 2.9 2.9 0 0 1-.25 5.75h-1M8 7v7.5M5.5 12l2.5 2.5 2.5-2.5\"/>";
    SpeakerLoudFill => "speaker.wave.3.fill", "<path d=\"M1 6h2L7 2.5v11L3 10H1Z\" fill=\"#000\" stroke=\"none\"/><path d=\"M9 6.5a2.5 2.5 0 0 1 0 3M11 4.75a5.25 5.25 0 0 1 0 6.5M13 3a8 8 0 0 1 0 10\"/>";
    QuoteBubbleFill => "quote.bubble.fill", "<defs><mask id=\"c\"><rect width=\"16\" height=\"16\" fill=\"#fff\"/><circle cx=\"5.75\" cy=\"6\" r=\"1.4\" fill=\"#000\" stroke=\"none\"/><circle cx=\"10.25\" cy=\"6\" r=\"1.4\" fill=\"#000\" stroke=\"none\"/><path d=\"M6.25 6.5q0 2-1.5 2.75M10.75 6.5q0 2-1.5 2.75\"/></mask></defs><g mask=\"url(#c)\"><path d=\"M3.5 1.75h9a2.75 2.75 0 0 1 2.75 2.75v5a2.75 2.75 0 0 1-2.75 2.75h-5l-4 2.5v-2.5A2.75 2.75 0 0 1 .75 9.5v-5A2.75 2.75 0 0 1 3.5 1.75Z\" fill=\"#000\" stroke=\"none\"/></g>";
    BatteryLow => "battery.25", "<rect x=\"1.25\" y=\"4.25\" width=\"12\" height=\"7.5\" rx=\"1.75\"/><path d=\"M15 7v2\"/><rect x=\"2.75\" y=\"5.75\" width=\"2.5\" height=\"4\" rx=\"0.5\" fill=\"#000\" stroke=\"none\"/>";
    BatteryCharging => "battery.100.bolt", "<rect x=\"1.25\" y=\"4.25\" width=\"12\" height=\"7.5\" rx=\"1.75\"/><path d=\"M15 7v2\"/><path d=\"M8.75 4.75 4.5 8.5H7l-1.25 3L10 7.25H7.5Z\" fill=\"#000\" stroke=\"none\"/>";
    RadioWaves => "dot.radiowaves.left.and.right", "<path d=\"M4.75 4.75a4.6 4.6 0 0 0 0 6.5M11.25 4.75a4.6 4.6 0 0 1 0 6.5M2.75 2.75a7.5 7.5 0 0 0 0 10.5M13.25 2.75a7.5 7.5 0 0 1 0 10.5\"/><circle cx=\"8\" cy=\"8\" r=\"1.65\" fill=\"#000\" stroke=\"none\"/>";
    AntennaOff => "antenna.radiowaves.left.and.right.slash", "<path d=\"M1.5 1.5l13 13M8 10.75v3.5M4 6.5a4 4 0 0 0 .75 4.5M11.25 4.75a4.5 4.5 0 0 1 1 4.25M2 4.75a7.25 7.25 0 0 0 1 8.5M13 2.75a7.25 7.25 0 0 1 1.25 8.5\"/>";
    CableConnector => "cable.connector", "<rect x=\"4.25\" y=\"5.5\" width=\"7.5\" height=\"5.75\" rx=\"1.25\"/><path d=\"M5.75 5.5V1.75h4.5V5.5M8 11.25v3.5M6.75 8.25h2.5\"/>";
    Processor => "cpu", "<rect x=\"3\" y=\"3\" width=\"10\" height=\"10\" rx=\"1.25\"/><rect x=\"5.75\" y=\"5.75\" width=\"4.5\" height=\"4.5\" rx=\"0.5\"/><path d=\"M5 1v2M8 1v2M11 1v2M5 13v2M8 13v2M11 13v2M1 5h2M1 8h2M1 11h2M13 5h2M13 8h2M13 11h2\"/>";
    Network => "network", "<circle cx=\"8\" cy=\"8\" r=\"6.25\"/><path d=\"M2 6h12M2 10h12M8 1.75Q2.5 8 8 14.25Q13.5 8 8 1.75Z\"/>";
    ExternalDrive => "externaldrive", "<rect x=\"1.5\" y=\"8.25\" width=\"13\" height=\"5\" rx=\"1.5\"/><path d=\"M1.75 9 4 3.5q.25-.75 1.25-.75h5.5q1 0 1.25.75L14.25 9M4 10.75h.25M10 10.75h2\"/>";
    InternalDrive => "internaldrive", "<rect x=\"2.75\" y=\"1.5\" width=\"10.5\" height=\"13\" rx=\"1.75\"/><circle cx=\"8\" cy=\"7.25\" r=\"3\"/><path d=\"M8 7.25l3.25 4.5\"/>";
    Gyroscope => "gyroscope", "<circle cx=\"8\" cy=\"8\" r=\"5\"/><path d=\"M2 2l12 12M2.5 8.25Q.5 11.5 2 13T8 12M13.5 7.75Q15.5 4.5 14 3T8 4M3 13 13 3\"/>";
    Headset => "visionpro", "<path d=\"M2 5Q3 3.5 8 3.5T14 5q1.5 2.75.25 6a2.5 2.5 0 0 1-3.75.75L9 10.5q-1-1-2 0l-1.5 1.25A2.5 2.5 0 0 1 1.75 11Q.5 7.75 2 5ZM4 6.5Q8 5 12 6.5\"/>";
    HandRaised => "hand.raised", "<path d=\"M5 9V3.5a1.1 1.1 0 0 1 2.2 0V7 2.25a1.1 1.1 0 0 1 2.2 0V7 3.25a1.1 1.1 0 0 1 2.2 0V8 5.5a1.1 1.1 0 0 1 2.2 0V10a4.5 4.5 0 0 1-4.5 4.5H8q-2 0-3.5-2L1.75 8.75q-1-2.25 1.25-1.5Z\"/>";
    Cursor => "cursorarrow", "<path d=\"M2.75 1.5 14 8.25l-5 .75 2.5 4.25-2.5 1.5-2.5-4.5L3 13Z\"/>";
    PianoKeys => "pianokeys", "<rect x=\"1.75\" y=\"2.75\" width=\"12.5\" height=\"10.5\" rx=\"2\"/><path d=\"M6 2.75v10.5M10 2.75v10.5\"/><rect x=\"4.75\" y=\"3\" width=\"2.5\" height=\"5.75\" rx=\"0.35\" fill=\"#000\" stroke=\"none\"/><rect x=\"8.75\" y=\"3\" width=\"2.5\" height=\"5.75\" rx=\"0.35\" fill=\"#000\" stroke=\"none\"/>";
    MapPin => "mappin.and.ellipse", "<circle cx=\"8\" cy=\"4\" r=\"2.5\"/><path d=\"M8 6.5v5M4.75 9.25C.25 10 0 14.5 8 14.5S15.75 10 11.25 9.25\"/>";
    PersonKey => "person.badge.key", "<circle cx=\"6\" cy=\"5\" r=\"2.75\"/><path d=\"M1.5 13.5a4.5 4.5 0 0 1 6.75-3.9M13 10l-4.25 4.25M10.25 12.75l1 1\"/><circle cx=\"13\" cy=\"8.25\" r=\"1.85\"/>";
    PersonClock => "person.crop.circle.badge.clock", "<path d=\"M7.75 13.75A6 6 0 1 1 13.5 7M3 11.25q1.75-2.5 5-2.25M12 10.5v1.75h1.25\"/><circle cx=\"7.25\" cy=\"5.75\" r=\"1.75\"/><circle cx=\"12\" cy=\"12\" r=\"3\"/>";
}

pub struct IconElement {
    icon: Icon,
    size: Pixels,
    color: Hsla,
    weight: SymbolWeight,
    centres_ink: bool,
    symbol: Option<SharedString>,
    spin: Option<Duration>,
    fit: Option<(f32, f32)>,
    pieces: Option<GlyphPieces>,
    under: Option<&'static str>,
}

pub struct PlacedGlyph {
    pub bounds: Bounds<Pixels>,
    pub scale_factor: f32,
    pub point: f32,
    pub mask: Option<Arc<SymbolMask>>,
    pub gained: Option<Arc<InkGained>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphPiece {
    pub clip: Bounds<Pixels>,
    pub opacity: f32,
    pub scale: f32,
    pub glyph: Option<&'static str>,
    pub over: Option<f32>,
}

impl GlyphPiece {
    pub fn of_own(clip: Bounds<Pixels>, opacity: f32, scale: f32) -> Self {
        GlyphPiece {
            clip,
            opacity,
            scale,
            glyph: None,
            over: None,
        }
    }
}

pub type GlyphPieces = Rc<dyn Fn(&PlacedGlyph) -> Vec<GlyphPiece>>;

impl Icon {
    pub fn from_symbol(name: &str) -> Option<Icon> {
        Icon::ALL
            .iter()
            .copied()
            .find(|glyph| glyph.symbol_name() == name)
    }

    pub fn symbol_name(self) -> &'static str {
        let key = self.key();
        key.strip_prefix("ardia-icon:").unwrap_or(key)
    }
}

pub fn icon(icon: Icon, side: f32, color: impl Into<Hsla>) -> IconElement {
    IconElement {
        icon,
        size: px(side),
        color: color.into(),
        weight: SymbolWeight::Regular,
        centres_ink: false,
        symbol: None,
        spin: None,
        fit: None,
        pieces: None,
        under: None,
    }
}

pub fn symbol_icon(
    name: impl Into<SharedString>,
    fallback: Icon,
    side: f32,
    color: impl Into<Hsla>,
) -> IconElement {
    let name = name.into();
    let mut element = icon(
        Icon::from_symbol(name.as_ref()).unwrap_or(fallback),
        side,
        color,
    );
    element.symbol = Some(name);
    element
}

impl IconElement {
    pub fn weight(mut self, weight: SymbolWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn centres_ink(mut self) -> Self {
        self.centres_ink = true;
        self
    }

    pub fn spinning(mut self, turn: Duration) -> Self {
        self.spin = Some(turn);
        self
    }

    pub fn fit_within(mut self, width: f32, height: f32) -> Self {
        self.fit = Some((width, height));
        self
    }

    pub fn in_pieces(mut self, pieces: GlyphPieces) -> Self {
        self.pieces = Some(pieces);
        self
    }

    pub fn over_glyph(mut self, under: &'static str) -> Self {
        self.under = Some(under);
        self
    }

    fn paint_pieces(
        &self,
        pieces: &GlyphPieces,
        glyph: SymbolGlyph,
        (frame, placed): (Bounds<Pixels>, Bounds<Pixels>),
        fit: f32,
        window: &mut Window,
    ) -> Result<(), anyhow::Error> {
        let scale_factor = window.scale_factor();
        let (point_size, weight) = (f32::from(self.size), self.weight);
        fn raster(
            name: &str,
            point_size: f32,
            weight: SymbolWeight,
            scale: f32,
        ) -> SymbolRaster<'_> {
            SymbolRaster {
                name,
                point_size,
                weight,
                scale,
            }
        }
        let own_name = self.symbol_raster_name();
        let mask = cached_symbol_mask(&raster(&own_name, point_size, weight, scale_factor), fit);
        let other = |name: &str| {
            let drawn = drawn_symbol_name(name);
            fitted_symbol_glyph(
                &raster(&drawn, point_size, weight, scale_factor),
                fit,
                hsla(SYMBOL_MASK),
            )
            .map(|other| {
                let at = glyph_bounds(frame, &other, scale_factor, self.centres_ink);
                (other.image, at)
            })
        };
        let gained = self.under.and_then(|under| {
            other(under)?;
            let under = drawn_symbol_name(under);
            ink_gained_for(
                &raster(&own_name, point_size, weight, scale_factor),
                &raster(&under, point_size, weight, scale_factor),
                fit,
            )
        });
        let shown = pieces(&PlacedGlyph {
            bounds: placed,
            scale_factor,
            point: f32::from(self.size),
            mask,
            gained: gained.clone(),
        });
        for piece in shown {
            if piece.opacity <= 0.0 || piece.scale <= 0.0 || piece.clip.is_empty() {
                continue;
            }
            let base = match piece.glyph {
                None => Some((glyph.image.clone(), placed)),
                Some(name) => other(name),
            };
            let Some((image, at)) = base else {
                continue;
            };
            let over = piece.over.and_then(|share| {
                let gained = gained.as_ref()?;
                let column = |x: Pixels| {
                    (f32::from(x - at.origin.x) * scale_factor).round().max(0.0) as usize
                };
                gained
                    .any_in_columns(column(piece.clip.left()), column(piece.clip.right()))
                    .then(|| (gained.image.clone(), share))
            });
            let color = self.color;
            let paint = |window: &mut Window| {
                window.with_content_mask(Some(ContentMask { bounds: piece.clip }), |window| {
                    let unit = TransformationMatrix::unit();
                    match over {
                        None => window.paint_image_mask(
                            at,
                            image,
                            0,
                            unit,
                            color.opacity(piece.opacity.min(1.0)),
                        ),
                        Some((gained, share)) => window.with_opacity(
                            Some(color.a * piece.opacity.min(1.0)),
                            true,
                            |window| {
                                let solid = Hsla { a: 1.0, ..color };
                                window.paint_image_mask(at, image, 0, unit, solid)?;
                                window.paint_image_mask(
                                    at,
                                    gained,
                                    0,
                                    unit,
                                    solid.opacity(share.clamp(0.0, 1.0)),
                                )
                            },
                        ),
                    }
                })
            };
            if piece.scale < 1.0 {
                window.with_transform(
                    piece.clip.center(),
                    piece.scale,
                    gpui::radians(0.0),
                    paint,
                )?;
            } else {
                paint(window)?;
            }
        }
        Ok(())
    }

    fn symbol_raster_name(&self) -> std::borrow::Cow<'_, str> {
        drawn_symbol_name(
            self.symbol
                .as_deref()
                .unwrap_or_else(|| self.icon.symbol_name()),
        )
    }

    fn fitted_symbol(&self, window: &Window) -> Option<(SymbolGlyph, f32)> {
        let name = self.symbol_raster_name();
        let raster = SymbolRaster {
            name: &name,
            point_size: f32::from(self.size),
            weight: self.weight,
            scale: window.scale_factor(),
        };
        let glyph = fitted_symbol_glyph(&raster, 1.0, hsla(SYMBOL_MASK))?;
        let ratio = self.fit.map_or(1.0, |(width, height)| {
            symbol_fit(glyph.width, glyph.height, width, height)
        });
        if ratio >= 1.0 {
            return Some((glyph, 1.0));
        }
        let small = fitted_symbol_glyph(&raster, ratio, hsla(SYMBOL_MASK))?;
        Some((
            SymbolGlyph {
                ink_offset: (glyph.ink_offset.0 * ratio, glyph.ink_offset.1 * ratio),
                ..small
            },
            ratio,
        ))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn symbols_shrink_to_fit_their_frame_like_the_old_symbol_view() {
        assert_eq!(symbol_fit(16.0, 12.0, 16.0, 10.0), 10.0 / 12.0);
        assert_eq!(symbol_fit(10.0, 14.0, 16.0, 16.0), 1.0);
        assert_eq!(symbol_fit(20.0, 10.0, 16.0, 10.0), 0.8);
        assert_eq!(symbol_fit(0.0, 10.0, 16.0, 10.0), 1.0);
        let fitted = icon(Icon::PersonPair, 10.0, gpui::black()).fit_within(16.0, 10.0);
        assert_eq!(fitted.fit, Some((16.0, 10.0)));
    }

    #[test]
    fn any_system_symbol_name_draws_with_a_table_fallback() {
        let known = symbol_icon("doc.plaintext", Icon::Puzzle, 13.0, gpui::black());
        assert_eq!(known.icon, Icon::DocPlaintext);
        assert_eq!(known.symbol.as_deref(), Some("doc.plaintext"));
        let other = symbol_icon("no.such.symbol", Icon::Puzzle, 13.0, gpui::black());
        assert_eq!(other.icon, Icon::Puzzle);
        assert_eq!(other.symbol.as_deref(), Some("no.such.symbol"));
    }

    #[test]
    fn symbols_name_their_icons() {
        assert_eq!(Icon::from_symbol("doc.plaintext"), Some(Icon::DocPlaintext));
        assert_eq!(Icon::from_symbol("no.such.symbol"), None);
        assert_eq!(Icon::SidebarLeft.symbol_name(), "sidebar.left");
        assert_eq!(Icon::ArdiaMark.symbol_name(), "ardia.mark");
    }

    #[test]
    fn icons_draw_regular_until_asked_and_fall_back_to_svg_without_a_renderer() {
        let plain = icon(Icon::ChevronLeft, 13.0, gpui::black());
        assert_eq!(plain.weight, SymbolWeight::Regular);
        assert!(!plain.centres_ink);
        assert!(plain.spin.is_none());
        let tuned = plain.weight(SymbolWeight::Medium).centres_ink();
        assert_eq!(tuned.weight, SymbolWeight::Medium);
        assert!(tuned.centres_ink);
        assert!(
            symbol_glyph(
                &SymbolRaster {
                    name: Icon::ChevronLeft.symbol_name(),
                    point_size: 13.0,
                    weight: SymbolWeight::Medium,
                    scale: 2.0,
                },
                gpui::black(),
            )
            .is_none()
        );
    }

    use super::*;
    use crate::primitives::symbol_glyphs::symbol_glyph;
    use std::collections::HashSet;

    #[test]
    fn every_icon_has_a_unique_key_and_draws_its_own_bundled_glyph() {
        let mut keys = HashSet::new();
        for icon in Icon::ALL {
            assert!(keys.insert(icon.key()), "{icon:?}");
            crate::icon_picker::symbols::assert_draws_own_bundled_glyph(icon.symbol_name());
        }
        assert!(Icon::ALL.len() >= 70);
    }
}
