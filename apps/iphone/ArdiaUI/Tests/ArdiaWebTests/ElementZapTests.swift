import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct ElementZapSelectorTests {
  @Test func `clean selectors pass through trimmed`() {
    #expect(ElementZapSelector.sanitized("  aside.ad-slot \n") == "aside.ad-slot")
    #expect(ElementZapSelector.sanitized("#app main section.feed article.card:nth-of-type(2)") == "#app main section.feed article.card:nth-of-type(2)")
    #expect(ElementZapSelector.sanitized("div[data-role='banner']") == "div[data-role='banner']")
  }

  @Test(arguments: [
    "", "   ", "div { color: red }", "a;b", "<script>", "div > p", "a\\b", "a`b", "@media", "a /* x */", "p*/",
    "div:nth-of-type(2", "div[x=1", "a[title='x]", "a)b(", "caf\u{E9}", "a\tb",
  ])
  func `selectors that could break out of a rule are refused`(selector: String) {
    #expect(ElementZapSelector.sanitized(selector) == nil)
  }

  @Test func `brackets inside quotes do not count`() {
    #expect(ElementZapSelector.sanitized("a[title='(']") == "a[title='(']")
    #expect(ElementZapSelector.sanitized("a[title=\"]\"]") == "a[title=\"]\"]")
  }

  @Test func `selectors longer than the store allows are refused`() {
    let longest = String(repeating: "a", count: ElementZapSelector.longest)
    #expect(longest.utf8.count == ElementZapSelector.longest)
    #expect(ElementZapSelector.sanitized(longest) == longest)
    #expect(ElementZapSelector.sanitized(longest + "b") == nil)
  }

  @Test func `lists drop duplicates and invalid entries and stop at the host limit`() {
    #expect(ElementZapSelector.sanitized(all: ["p", " p ", "a{", ".x", "p"]) == ["p", ".x"])
    let many = (0..<150).map { ".c\($0)" }
    #expect(ElementZapSelector.sanitized(all: many).count == ElementZapSelector.mostPerHost)
  }

  @Test func `a full host refuses a new hide but still accepts one it already has`() {
    let full = (0..<ElementZapSelector.mostPerHost).map { ".c\($0)" }
    #expect(!ElementZapSelector.canAdd("#extra", to: full))
    #expect(ElementZapSelector.canAdd(".c7", to: full))
    #expect(ElementZapSelector.canAdd("#extra", to: Array(full.dropLast())))
    #expect(ElementZapSelector.canAdd("p", to: []))
  }

  @Test func `a failed restore puts the selectors back without duplicates`() {
    #expect(ElementZapSelector.restoring(["p"], into: ["aside"]) == ["aside", "p"])
    #expect(ElementZapSelector.restoring(["p", "aside"], into: ["aside", "nav"]) == ["aside", "nav", "p"])
    #expect(ElementZapSelector.restoring([], into: ["aside"]) == ["aside"])
    let full = (0..<ElementZapSelector.mostPerHost).map { ".c\($0)" }
    #expect(ElementZapSelector.restoring(["#extra"], into: full) == full)
  }
}

@Suite struct ElementZapLadderTests {
  let chain = ["p.txt", "article.card:nth-of-type(2)", "section.feed", "main", "#app"]

  @Test func `a pick starts at the tapped element`() throws {
    let ladder = try #require(ElementZapLadder(chain: chain))
    #expect(ladder.selector == "p.txt")
    #expect(ladder.canWiden)
    #expect(!ladder.canNarrow)
  }

  @Test func `wider walks up and narrower steps back down`() throws {
    var ladder = try #require(ElementZapLadder(chain: chain))
    let step1 = ladder.widen()
    #expect(step1)
    #expect(ladder.selector == "article.card:nth-of-type(2)")
    let step2 = ladder.widen()
    #expect(step2)
    #expect(ladder.selector == "section.feed")
    let back1 = ladder.narrow()
    #expect(back1)
    #expect(ladder.selector == "article.card:nth-of-type(2)")
    let back2 = ladder.narrow()
    #expect(back2)
    let back3 = ladder.narrow()
    #expect(!back3)
    #expect(ladder.selector == "p.txt")
  }

  @Test func `wider stops at the outermost element before the body`() throws {
    var ladder = try #require(ElementZapLadder(chain: chain))
    while ladder.widen() {}
    #expect(ladder.selector == "#app")
    #expect(!ladder.canWiden)
    #expect(ladder.canNarrow)
  }

  @Test func `bad entries are dropped and the chain is capped`() throws {
    let ladder = try #require(ElementZapLadder(chain: ["a{}", "p"] + (0..<20).map { "div.d\($0)" }))
    #expect(ladder.chain.first == "p")
    #expect(ladder.chain.count == ElementZapLadder.deepest)
    #expect(ElementZapLadder(chain: []) == nil)
    #expect(ElementZapLadder(chain: ["x;y"]) == nil)
  }

  @Test func `only pick messages with a chain of strings become a ladder`() {
    #expect(ElementZapLadder(message: ["type": "pick", "chain": ["p", "main"]] as [String: Any])?.chain == ["p", "main"])
    #expect(ElementZapLadder(message: ["type": "pick", "chain": [String]()] as [String: Any]) == nil)
    #expect(ElementZapLadder(message: ["type": "hide", "chain": ["p"]] as [String: Any]) == nil)
    #expect(ElementZapLadder(message: ["type": "pick", "chain": [1, 2]] as [String: Any]) == nil)
    #expect(ElementZapLadder(message: "p") == nil)
    #expect(ElementZapLadder(message: nil) == nil)
  }
}

@Suite struct ElementZapSessionTests {
  @Test func `nothing can be hidden until something is picked`() {
    let session = ElementZapSession()
    #expect(!session.canHide)
    #expect(!session.canWiden)
    #expect(!session.canNarrow)
    #expect(!session.canUndo)
  }

  @Test func `hiding records an undo step and clears the selection`() {
    var session = ElementZapSession()
    let picked = session.pick(ElementZapLadder(chain: ["p", "main"]))
    #expect(picked == "p")
    let widened = session.widen()
    #expect(widened == "main")
    let widenedAgain = session.widen()
    #expect(widenedAgain == nil)
    let narrowed = session.narrow()
    #expect(narrowed == "p")
    let hidden = session.hide()
    #expect(hidden == "p")
    #expect(!session.canHide)
    #expect(session.canUndo)
    let hiddenAgain = session.hide()
    #expect(hiddenAgain == nil)
  }

  @Test func `undo restores the most recent hide first`() {
    var session = ElementZapSession()
    _ = session.pick(ElementZapLadder(chain: ["p"]))
    _ = session.hide()
    _ = session.pick(ElementZapLadder(chain: ["aside"]))
    _ = session.hide()
    let firstUndo = session.undo()
    #expect(firstUndo == "aside")
    let secondUndo = session.undo()
    #expect(secondUndo == "p")
    let thirdUndo = session.undo()
    #expect(thirdUndo == nil)
    #expect(!session.canUndo)
  }

  @Test func `hiding the same selector twice keeps one undo step`() {
    var session = ElementZapSession()
    for _ in 0..<2 {
      _ = session.pick(ElementZapLadder(chain: ["p"]))
      _ = session.hide()
    }
    #expect(session.undoStack == ["p"])
  }

  @Test func `the undo stack keeps only the latest steps`() {
    var session = ElementZapSession()
    for index in 0..<(ElementZapSession.deepestUndo + 5) {
      _ = session.pick(ElementZapLadder(chain: [".i\(index)"]))
      _ = session.hide()
    }
    #expect(session.undoStack.count == ElementZapSession.deepestUndo)
    #expect(session.undoStack.last == ".i\(ElementZapSession.deepestUndo + 4)")
  }

  @Test func `a tap on nothing clears the selection`() {
    var session = ElementZapSession()
    _ = session.pick(ElementZapLadder(chain: ["p"]))
    let cleared = session.pick(nil)
    #expect(cleared == nil)
    #expect(!session.canHide)
  }
}

@Suite struct ElementZapPageTests {
  @Test func `the page reports zapping and hidden counts`() {
    let page = PageState(tabID: "t", isPrivate: false, url: URL(string: "https://example.com/"))
    #expect(!page.isZapping)
    #expect(page.hiddenCount == 0)
    page.zap = ElementZapSession()
    page.hiddenSelectors = ["p", "aside"]
    #expect(page.isZapping)
    #expect(page.hiddenCount == 2)
  }

  @Test func `only painted web pages can hide items`() {
    let page = PageState(tabID: "t", isPrivate: false, url: URL(string: "https://example.com/"))
    #expect(!page.canHideItems)
    page.hasPainted = true
    #expect(page.canHideItems)
    let start = PageState(tabID: "s", isPrivate: false, url: URL(string: "about:blank"))
    start.hasPainted = true
    #expect(!start.canHideItems)
  }

  @Test func `the script hides with the same style id and mark it reads back`() {
    let arguments = ElementZapScript.arguments(.hide, selector: "p")
    #expect(arguments["command"] as? String == "hide")
    #expect(arguments["selector"] as? String == "p")
    #expect((arguments["selectors"] as? [String])?.isEmpty == true)
    #expect(ElementZapScript.source.contains("'\(ElementZapScript.styleID)'"))
    #expect(ElementZapScript.source.contains("'\(ElementZapScript.mark)'"))
    #expect(ElementZapScript.source.contains("messageHandlers.\(ElementZapScript.handler)."))
    for command in ["apply", "start", "highlight", "hide", "restore", "stop"] {
      #expect(ElementZapScript.Command(rawValue: command) != nil)
      #expect(ElementZapScript.source.contains("case '\(command)':"))
    }
  }

  @Test func `the fallback watches class and id changes but not its own style writes`() {
    #expect(ElementZapScript.source.contains("attributes: true, attributeFilter: ['id', 'class']"))
    #expect(!ElementZapScript.source.contains("attributeFilter: ['id', 'class', 'style']"))
  }

  @Test func `a page restored from the back forward cache stops picking`() {
    #expect(ElementZapScript.source.contains("'pageshow'"))
    #expect(ElementZapScript.source.contains("event.persisted && state.picking"))
  }

  @Test func `the unconnected store reads as an empty saved set rather than a failure`() async {
    let store = UnconnectedHiddenElementStore()
    let saved = await store.selectors(for: "example.com")
    #expect(saved?.isEmpty == true)
    let unhid = await store.unhide("p", on: "example.com")
    #expect(!unhid)
  }
}
