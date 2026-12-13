#if os(iOS)
import AVFoundation
import SwiftUI
import Vision
import VisionKit

struct PhraseScanner: UIViewControllerRepresentable {
  static let longestCode = 1024

  let onCode: (String) -> Void

  static var isAvailable: Bool { DataScannerViewController.isSupported && DataScannerViewController.isAvailable }

  static func state(reported: ScannerState) -> ScannerState {
    guard reported == .scanning || reported == .rejected else { return reported }
    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .denied, .restricted: return .denied
    default: return DataScannerViewController.isSupported ? reported : .unavailable
    }
  }

  func makeUIViewController(context: Context) -> DataScannerViewController {
    let scanner = DataScannerViewController(
      recognizedDataTypes: [.barcode(symbologies: [.qr])],
      qualityLevel: .balanced,
      recognizesMultipleItems: false,
      isHighFrameRateTrackingEnabled: false,
      isHighlightingEnabled: false
    )
    scanner.delegate = context.coordinator
    try? scanner.startScanning()
    return scanner
  }

  func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
    context.coordinator.onCode = onCode
  }

  static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) {
    scanner.stopScanning()
  }

  func makeCoordinator() -> Coordinator { Coordinator(onCode: onCode) }

  final class Coordinator: NSObject, DataScannerViewControllerDelegate {
    var onCode: (String) -> Void
    private var lastCode: String?

    init(onCode: @escaping (String) -> Void) {
      self.onCode = onCode
    }

    func dataScanner(_ dataScanner: DataScannerViewController, didAdd addedItems: [RecognizedItem], allItems: [RecognizedItem]) {
      for item in addedItems {
        guard case .barcode(let barcode) = item, let text = barcode.payloadStringValue, text.utf8.count <= PhraseScanner.longestCode, text != lastCode else { continue }
        lastCode = text
        onCode(text)
        return
      }
    }
  }
}
#endif
