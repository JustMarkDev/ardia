import Foundation
import Testing
@testable import ArdiaWeb

@Suite struct DownloadNameTests {
  @Test func `bidi overrides cannot disguise an extension`() {
    let spoof = "invoice\u{202E}fdp.exe"
    let cleaned = DownloadName.clean(spoof)
    #expect(cleaned == "invoicefdp.exe")
    #expect(!cleaned.unicodeScalars.contains { $0.properties.generalCategory == .format })
  }

  @Test(arguments: ["\u{200E}", "\u{200F}", "\u{2066}", "\u{2069}", "\u{061C}", "\u{FEFF}", "\u{0000}", "\u{001B}", "\u{2028}", "\u{E000}"])
  func `control and format characters are removed`(_ scalar: String) {
    #expect(DownloadName.clean("a" + scalar + "b.txt") == "ab.txt")
  }

  @Test func `path separators and reserved characters cannot escape the folder`() {
    #expect(DownloadName.clean("../../etc/passwd") == "etc-passwd")
    #expect(DownloadName.clean("a\\b:c*d?e\"f<g>h|i.txt") == "a-b-c-d-e-f-g-h-i.txt")
    #expect(DownloadName.clean(".hidden") == "hidden")
    #expect(DownloadName.clean("trailing...") == "trailing")
  }

  @Test func `names are capped at 80 characters and keep their extension`() {
    let long = String(repeating: "a", count: 200) + ".pdf"
    let capped = DownloadName.clean(long)
    #expect(capped.count == DownloadName.longest)
    #expect(capped.hasSuffix(".pdf"))
  }

  @Test func `an implausible extension is not protected by the cap`() {
    let long = String(repeating: "b", count: 100) + "." + String(repeating: "x", count: 40)
    #expect(DownloadName.clean(long).count == DownloadName.longest)
  }

  @Test func `the shown name prefers the suggestion, then the path, then a fallback`() {
    #expect(DownloadName.shown(suggested: "report.pdf", url: URL(string: "https://e.com/x.zip")) == "report.pdf")
    #expect(DownloadName.shown(suggested: "\u{202E}", url: URL(string: "https://e.com/x.zip")) == "x.zip")
    #expect(DownloadName.shown(suggested: nil, url: URL(string: "https://e.com/")) == DownloadName.fallback)
    #expect(DownloadName.shown(suggested: nil, url: URL(string: "data:text/plain,hi")) == DownloadName.fallback)
  }

  @Test func `unique names count up and stay within the cap`() {
    let taken: Set<String> = ["a.txt", "a 2.txt"]
    #expect(DownloadName.unique("a.txt") { taken.contains($0) } == "a 3.txt")
    #expect(DownloadName.unique("b.txt") { taken.contains($0) } == "b.txt")
    let long = String(repeating: "c", count: 76) + ".txt"
    let next = DownloadName.unique(long) { $0 == long }
    #expect(next.count <= DownloadName.longest)
    #expect(next.hasSuffix(" 2.txt"))
  }

  @Test func `attachments and unshowable main frame responses download`() {
    #expect(ResponseDownload.wanted(canShow: true, isMainFrame: true, disposition: "attachment; filename=a.pdf"))
    #expect(ResponseDownload.wanted(canShow: true, isMainFrame: true, disposition: " Attachment"))
    #expect(ResponseDownload.wanted(canShow: false, isMainFrame: true, disposition: nil))
    #expect(!ResponseDownload.wanted(canShow: true, isMainFrame: true, disposition: "inline"))
    #expect(!ResponseDownload.wanted(canShow: false, isMainFrame: false, disposition: "attachment"))
  }
}
