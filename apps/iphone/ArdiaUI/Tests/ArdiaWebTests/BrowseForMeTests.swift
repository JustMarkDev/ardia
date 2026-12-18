import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct ResearchExcerptsTests {
  static let sources = [
    ResearchSource(id: 1, url: URL(string: "https://beans.example/grinders")!, title: "Grinders", siteName: "Beans", paragraphs: [
      "Short.",
      "A burr grinder crushes coffee beans to an even size, which keeps espresso shots consistent from one cup to the next.",
      "Blade grinders chop beans unevenly and are cheaper to buy.",
    ]),
    ResearchSource(id: 2, url: URL(string: "https://cafe.example/espresso")!, title: "Espresso", siteName: "Cafe", paragraphs: [
      "Espresso needs a fine and even grind, so most baristas choose a burr grinder over a blade grinder.",
    ]),
  ]

  @Test func `each source gives its best matching line with its citation`() {
    let answer = ResearchExcerpts.answer(query: "best espresso grinder", sources: Self.sources)
    let lines = answer.split(separator: "\n").map(String.init)
    #expect(lines.count == 2)
    #expect(lines[0].hasPrefix("- A burr grinder crushes"))
    #expect(lines[0].hasSuffix("[1]"))
    #expect(lines[1].hasSuffix("[2]"))
    #expect(ResearchAnswer.citations(in: answer) == [1, 2])
  }

  @Test func `pages without usable sentences give no excerpt`() {
    let thin = [ResearchSource(id: 1, url: URL(string: "https://a.example")!, title: "A", siteName: "A", paragraphs: ["Too short."])]
    #expect(ResearchExcerpts.answer(query: "anything", sources: thin).isEmpty)
  }
}

@Suite struct PageSummaryResultTests {
  @Test func `written summaries share their lead and labelled rows`() {
    let text = "= Coffee keeps you alert.\n- bolt.fill | Caffeine | It blocks adenosine.\n- clock | Timing | Effects last hours.\n"
    let result = PageSummaryResult(text: text, writer: .onDevice, note: "On device.")
    #expect(result.outline.lead == "Coffee keeps you alert.")
    #expect(result.outline.rows.map(\.label) == ["Caffeine", "Timing"])
    #expect(result.sharedText(title: "Coffee") == "Coffee\n\nCoffee keeps you alert.\n\n• Caffeine: It blocks adenosine.\n• Timing: Effects last hours.")
  }

  @Test func `excerpt summaries read every line as plain info`() {
    let result = PageSummaryResult(text: "- First key line of the page.\n- Second key line.", writer: .excerpts, note: "Quoted.")
    #expect(result.outline.lead == "First key line of the page.")
    #expect(result.outline.rows.map(\.info) == ["Second key line."])
    #expect(result.outline.rows.allSatisfy { $0.symbol == nil && $0.label == nil })
  }

  @Test func `an unavailable model falls back to the page's key lines`() {
    let content = ReadableContent(
      url: "https://example.org", title: "Example", siteName: "", excerpt: "A description that is long enough to be quoted as a key line.",
      paragraphs: ["The first paragraph opens with a sentence that is long enough to quote. Then it goes on."],
      html: "", wordCount: 20, isArticle: true)
    let quoted = OnDeviceSummarizer.quote(content, reason: "No model.")
    #expect(quoted?.writer == .excerpts)
    #expect(quoted?.note == "No model.")
    #expect(quoted?.outline.lead == "A description that is long enough to be quoted as a key line.")
    #expect(quoted?.outline.rows.count == 1)
  }

  @Test func `summaries stay off until Pinch to Summarize is turned on`() throws {
    let defaults = try #require(UserDefaults(suiteName: "summaries-\(UUID().uuidString)"))
    let summarizer = OnDeviceSummarizer(defaults: defaults)
    #expect(summarizer.availability() == .turnedOff)
    defaults.set(true, forKey: "pageSummaries.enabled")
    #expect(summarizer.availability() == nil)
    var liveFlag = false
    let wired = OnDeviceSummarizer(defaults: defaults, isEnabled: { liveFlag })
    #expect(wired.availability() == .turnedOff)
    liveFlag = true
    #expect(wired.availability() == nil)
  }

  @Test func `streaming outline arrives paragraph by paragraph`() {
    let partialLead = PageSummaryOutline("= The article argues that", finished: false)
    #expect(partialLead.isEmpty)

    let completeLead = PageSummaryOutline("= Lead sentence.\n- bolt | Speed | Loads in", finished: false)
    #expect(completeLead.lead == "Lead sentence.")
    #expect(completeLead.rows.isEmpty)

    let completeRow = PageSummaryOutline("= Lead sentence.\n- bolt | Speed | Loads fast.\n- shield | Pri", finished: false)
    #expect(completeRow.lead == "Lead sentence.")
    #expect(completeRow.rows.count == 1)
    #expect(completeRow.rows[0].symbol == "bolt")
    #expect(completeRow.rows[0].label == "Speed")
    #expect(completeRow.rows[0].info == "Loads fast.")
  }
}

@Suite struct PagePinchTests {
  static let moment = PagePinch.Moment(page: "t1", navigation: 3, zoomScale: 1, minimumZoomScale: 1, isVisible: true, isLoading: false)

  @Test func `a deep pinch on the same page fires`() throws {
    var pinch = try #require(PagePinch(at: Self.moment))
    pinch.moved(to: 0.4)
    #expect(pinch.fires(.ended, at: Self.moment))
  }

  @Test func `a pinch that went outward, changed page or was cancelled does not fire`() throws {
    var outward = try #require(PagePinch(at: Self.moment))
    outward.moved(to: 1.2)
    outward.moved(to: 0.3)
    #expect(!outward.fires(.ended, at: Self.moment))
    var moved = try #require(PagePinch(at: Self.moment))
    moved.moved(to: 0.3)
    var navigated = Self.moment
    navigated.navigation = 4
    #expect(!moved.fires(.ended, at: navigated))
    #expect(!moved.fires(.cancelled, at: Self.moment))
  }

  @Test func `a zoomed in page never starts a summary pinch`() {
    var zoomed = Self.moment
    zoomed.zoomScale = 2
    #expect(PagePinch(at: zoomed) == nil)
  }
}

@Suite struct EarListeningTests {
  @Test func `holding the phone to the ear plays the ready answer and lowering it pauses`() {
    var listening = EarListening()
    #expect(listening.answerReady() == .none)
    #expect(listening.proximity(isNear: true) == .start(.earpiece))
    #expect(listening.proximity(isNear: false) == .pause)
    #expect(listening.state == .paused(.earpiece))
    #expect(listening.toggleSpeaker() == .resume(.speaker))
  }

  @Test func `spoken answers drop citations and close each line`() {
    #expect(SpokenAnswer.blocks("## Grinders\n- Burr grinders are even [1]\n- Blade grinders are cheap [2]") == [
      "Grinders.", "Burr grinders are even.", "Blade grinders are cheap.",
    ])
  }
}
