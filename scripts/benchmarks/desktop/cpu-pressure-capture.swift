import AppKit
import AVFoundation
import ScreenCaptureKit

struct RecordingError: Error {
    let reason: String
}

final class Frames: NSObject, SCStreamOutput, @unchecked Sendable {
    let writer: AVAssetWriter
    let input: AVAssetWriterInput
    let queue = DispatchQueue(label: "ardia.bench.capture")
    var timestamps: [Double] = []
    var discarded = 0
    let epoch = Date().timeIntervalSince1970 - CMClockGetTime(CMClockGetHostTimeClock()).seconds

    init(directory: URL, width: Int, height: Int) throws {
        writer = try AVAssetWriter(outputURL: directory.appendingPathComponent("window.mp4"), fileType: .mp4)
        input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
            AVVideoCompressionPropertiesKey: [
                AVVideoAverageBitRateKey: 12000000,
                AVVideoExpectedSourceFrameRateKey: 120,
            ],
        ])
        input.expectsMediaDataInRealTime = true
        input.mediaTimeScale = 60000
        writer.add(input)
        guard writer.startWriting() else { throw writer.error ?? RecordingError(reason: "cannot start encoder") }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, buffer.isValid, buffer.imageBuffer != nil,
              let rows = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let status = rows.first?[.status] as? Int, status == SCFrameStatus.complete.rawValue else { return }
        guard input.isReadyForMoreMediaData else {
            discarded += 1
            return
        }
        let time = buffer.presentationTimeStamp
        if timestamps.isEmpty { writer.startSession(atSourceTime: time) }
        guard input.append(buffer) else {
            discarded += 1
            return
        }
        timestamps.append((epoch + time.seconds) * 1000)
        if timestamps.count == 1 { FileHandle.standardOutput.write(Data("ready\n".utf8)) }
    }

    func finish(directory: URL) async throws {
        queue.sync { input.markAsFinished() }
        await writer.finishWriting()
        guard writer.status == .completed else { throw writer.error ?? RecordingError(reason: "encoder failed") }
        let data = try JSONSerialization.data(withJSONObject: ["discarded": discarded, "frames": timestamps])
        try data.write(to: directory.appendingPathComponent("capture.json"))
    }
}

@main
struct RecordWindow {
    @MainActor static func main() async throws {
        alarm(100)
        NSApplication.shared.setActivationPolicy(.prohibited)
        guard CGPreflightScreenCaptureAccess(), CommandLine.arguments.count == 3, let pid = Int32(CommandLine.arguments[1]) else {
            throw RecordingError(reason: "screen recording permission and a scratch app PID are required")
        }
        let directory = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
        let listing = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
        let windows = listing.windows.filter { $0.owningApplication?.processID == pid && $0.frame.width >= 600 && $0.frame.height >= 400 }
        guard let window = windows.max(by: { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }) else {
            throw RecordingError(reason: "scratch window missing")
        }
        let configuration = SCStreamConfiguration()
        configuration.minimumFrameInterval = CMTime(value: 1, timescale: 120)
        configuration.queueDepth = 5
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true
        configuration.width = Int(window.frame.width) / 2 * 2
        configuration.height = Int(window.frame.height) / 2 * 2
        configuration.pixelFormat = kCVPixelFormatType_32BGRA
        let frames = try Frames(directory: directory, width: configuration.width, height: configuration.height)
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let stream = SCStream(filter: filter, configuration: configuration, delegate: nil)
        try stream.addStreamOutput(frames, type: .screen, sampleHandlerQueue: frames.queue)
        try await stream.startCapture()
        _ = await Task.detached { readLine() }.value
        try await stream.stopCapture()
        try await frames.finish(directory: directory)
    }
}
