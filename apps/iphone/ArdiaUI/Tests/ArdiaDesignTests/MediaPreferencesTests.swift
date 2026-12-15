import Testing
@testable import ArdiaDesign

@Suite struct MediaPreferencesTests {
  @Test func `skip length keeps the offered choices and names matching symbols`() {
    #expect(MediaPreferences(skipSeconds: 30).skipSeconds == 30)
    #expect(MediaPreferences(skipSeconds: 30).skipBackSymbol == "gobackward.30")
    #expect(MediaPreferences(skipSeconds: 10).skipForwardSymbol == "goforward.10")
    #expect(MediaPreferences(skipSeconds: 7).skipSeconds == MediaPreferences.standardSkip)
    #expect(MediaPreferences(skipSeconds: .nan).skipSeconds == MediaPreferences.standardSkip)
  }
}
