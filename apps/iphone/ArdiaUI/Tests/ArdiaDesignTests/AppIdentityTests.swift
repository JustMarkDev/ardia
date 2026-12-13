import ArdiaDesign
import Testing

struct AppIdentityTests {
  @Test func unknownOrMissingNamesStayIsolated() {
    #expect(AppIdentity.resolve(nil) == .isolated)
    #expect(AppIdentity.resolve("") == .isolated)
    #expect(AppIdentity.resolve("Replacement") == .isolated)
    #expect(AppIdentity.resolve("production") == .isolated)
  }

  @Test(arguments: AppIdentity.Kind.allCases)
  func everyKindResolvesToItself(kind: AppIdentity.Kind) {
    #expect(AppIdentity.resolve(kind.rawValue).kind == kind)
  }

  @Test func testsRunAsTheIsolatedBuild() {
    #expect(AppIdentity.current == .isolated)
  }

  @Test func theReplacementMatchesTheShippingExpoApp() {
    let expo = AppIdentity.replacement
    #expect(expo.bundleRoot == "com.ardia.browser.ios")
    #expect(expo.appGroup == "group.com.ardia.browser.ios")
    #expect(expo.urlScheme == "ardia")
    #expect(expo.identifier("sync") == "com.ardia.browser.ios.sync")
    #expect(expo.identifier("in-app-logins") == "com.ardia.browser.ios.in-app-logins")
    #expect(expo.identifier("chatgpt") == "com.ardia.browser.ios.chatgpt")
    #expect(expo.identifier("control.search") == "com.ardia.browser.ios.control.search")
    #expect(expo.identifier("proximity.near") == "com.ardia.browser.ios.proximity.near")
  }

  @Test func onlyTheReplacementSharesAnythingWithExpo() {
    let expo = AppIdentity.replacement
    for other in AppIdentity.all where other != expo {
      #expect(other.bundleRoot != expo.bundleRoot)
      #expect(other.appGroup != expo.appGroup)
      #expect(other.urlScheme != expo.urlScheme)
      #expect(!other.bundleRoot.hasPrefix(expo.bundleRoot + "."))
    }
  }

  @Test func identitiesAreDistinct() {
    #expect(Set(AppIdentity.all.map(\.bundleRoot)).count == AppIdentity.all.count)
    #expect(Set(AppIdentity.all.map(\.appGroup)).count == AppIdentity.all.count)
    #expect(AppIdentity.knownURLSchemes.count == AppIdentity.all.count)
    #expect(AppIdentity.all.allSatisfy { $0.appGroup == "group." + $0.bundleRoot })
  }
}
