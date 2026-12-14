#if canImport(UIKit)
import ArdiaDesign
import SwiftUI

public struct PageFailureView: View {
  let failure: PageFailure
  let isRetrying: Bool
  let retry: () -> Void
  let visitAnyway: () -> Void

  public init(failure: PageFailure, isRetrying: Bool, retry: @escaping () -> Void, visitAnyway: @escaping () -> Void) {
    self.failure = failure
    self.isRetrying = isRetrying
    self.retry = retry
    self.visitAnyway = visitAnyway
  }

  @State private var showsDetails = false
  @State private var confirmsVisit = false
  @State private var failedRetries = 0

  public var body: some View {
    ContentUnavailableView {
      Label(failure.title, systemImage: failure.symbol)
        .symbolEffect(.pulse, options: .repeating, isActive: isRetrying)
        .symbolEffect(.wiggle, value: failedRetries)
    } description: {
      Text(failure.message)
    } actions: {
      Button(action: retry) {
        Text(String(localized: "Try Again"))
          .opacity(isRetrying ? 0 : 1)
          .overlay {
            if isRetrying { ProgressView() }
          }
      }
      .buttonStyle(.glass)
      .controlSize(.large)
      .disabled(isRetrying)
      if failure.canVisitAnyway {
        if showsDetails {
          Text(PageFailure.untrustedDetails)
            .font(.footnote)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .transition(.opacity)
          Button(String(localized: "Visit Website")) { confirmsVisit = true }
            .buttonStyle(.borderless)
        } else {
          Button(String(localized: "Show Details")) {
            withAnimation(Motion.fade) { showsDetails = true }
          }
          .buttonStyle(.borderless)
        }
      }
    }
    .frame(maxWidth: .infinity, maxHeight: .infinity)
    .background(Color(uiColor: .systemBackground))
    .alert(String(localized: "Visit This Website?"), isPresented: $confirmsVisit) {
      Button(String(localized: "Cancel"), role: .cancel) {}
      Button(String(localized: "Visit Website"), role: .destructive, action: visitAnyway)
    } message: {
      Text(String(localized: "Its connection isn’t private, so information you send or see there could be read or changed by others."))
    }
    .onChange(of: failure) { showsDetails = false }
    .onChange(of: isRetrying) { was, now in
      if was, !now { failedRetries += 1 }
    }
  }
}

#Preview("Certificate") {
  PageFailureView(
    failure: PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateHasBadDate, failingURL: URL(string: "https://expired.badssl.com/"), hasCertificate: true)
      ?? .crashed,
    isRetrying: false, retry: {}, visitAnyway: {}
  )
}

#Preview("Offline") {
  PageFailureView(
    failure: PageFailure.from(domain: NSURLErrorDomain, code: NSURLErrorNotConnectedToInternet, failingURL: nil, hasCertificate: false) ?? .crashed,
    isRetrying: true, retry: {}, visitAnyway: {}
  )
}
#endif
