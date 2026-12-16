import Foundation
import MetalKit

let device = MTLCreateSystemDefaultDevice()!
let queue = device.makeCommandQueue()!
let args = CommandLine.arguments
let width = Int(args[1])!
let height = width * 9 / 16
struct Design: Decodable {
    struct Accent: Decodable { let spruce: String }
    struct Radius: Decodable { let frame: Float }
    struct Canvas: Decodable { let height: Float }
    let accent: Accent
    let radius: Radius
    let canvas: Canvas
}
let tokens = try Data(contentsOf: URL(fileURLWithPath: "src/design/system.json"))
let design = try JSONDecoder().decode(Design.self, from: tokens)
guard let rgb = UInt32(design.accent.spruce.dropFirst(), radix: 16) else { throw CocoaError(.fileReadCorruptFile) }
let constants = """
constant float3 ink = float3(\(rgb >> 16), \((rgb >> 8) & 255), \(rgb & 255)) / 255.;
constant float corner = \(design.radius.frame / design.canvas.height);
"""
let source = try String(contentsOfFile: "scripts/nocturne/paint.metal", encoding: .utf8)
let shader = source.replacingOccurrences(of: "using namespace metal;", with: "using namespace metal;\n" + constants)
let library = try device.makeLibrary(source: shader, options: nil)
let pipeline = try device.makeComputePipelineState(function: library.makeFunction(name: "expose")!)
func texture(_ file: String) throws -> MTLTexture {
    try MTKTextureLoader(device: device).newTexture(URL: URL(fileURLWithPath: file), options: [.SRGB: false, .generateMipmaps: true])
}
let alpine = try texture(args[2])
let mark = try texture("public/brand/mark.png")
let titles = try texture("public/nocturne/titles.png")
let comparison = ProcessInfo.processInfo.environment["ARDIA_COMPARE"] == "1"
let beforeStill = try texture("public/nocturne/before.png")
let afterStill = try texture(args[3])
let arrow = try texture("public/brand/cursor-arrow.png")
let points = try JSONDecoder().decode([[Int]].self, from: Data(contentsOf: URL(fileURLWithPath: "public/nocturne/moves.json")))
guard points.allSatisfy({ $0.count == 3 }), zip(points, points.dropFirst()).allSatisfy({ $0[0] < $1[0] }) else {
    throw CocoaError(.fileReadCorruptFile)
}
let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: 2720, height: 1600, mipmapped: true)
descriptor.storageMode = .shared
let film = device.makeTexture(descriptor: descriptor)!
let size = width * height * 4
let output = device.makeBuffer(length: size, options: .storageModeShared)!
let frames = args.dropFirst(4).compactMap { Int($0) }
let input = FileHandle.standardInput
for frame in frames.isEmpty ? Array(0..<891) : frames {
    try autoreleasepool {
        let length = film.width * film.height * 4
        guard let pixels = try input.read(upToCount: length), pixels.count == length else {
            throw CocoaError(.fileReadCorruptFile)
        }
        pixels.withUnsafeBytes {
            film.replace(region: MTLRegionMake2D(0, 0, film.width, film.height), mipmapLevel: 0, withBytes: $0.baseAddress!, bytesPerRow: film.width * 4)
        }
        let buffer = queue.makeCommandBuffer()!
        let blit = buffer.makeBlitCommandEncoder()!
        blit.generateMipmaps(for: film)
        blit.endEncoding()
        let pass = buffer.makeComputeCommandEncoder()!
        pass.setComputePipelineState(pipeline)
        pass.setTextures([film, alpine, mark], range: 0..<3)
        pass.setTextures([titles, beforeStill, afterStill, arrow], range: 3..<7)
        let point = points.last { $0[0] <= frame }
        var mouse = SIMD2<Float>(Float(point?[1] ?? 0), Float(point?[2] ?? 0))
        pass.setBytes(&mouse, length: 8, index: 2)
        pass.setBuffer(output, offset: 0, index: 0)
        var settings = SIMD4<UInt32>(UInt32(width), UInt32(height), UInt32(frame), comparison ? 1 : 0)
        pass.setBytes(&settings, length: 16, index: 1)
        pass.dispatchThreads(MTLSize(width: width, height: height, depth: 1), threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
        pass.endEncoding()
        buffer.commit()
        buffer.waitUntilCompleted()
        if let error = buffer.error { throw error }
        try FileHandle.standardOutput.write(contentsOf: Data(bytesNoCopy: output.contents(), count: size, deallocator: .none))
        if frame % 60 == 0 { FileHandle.standardError.write(Data("Frame \(frame)\n".utf8)) }
    }
}
