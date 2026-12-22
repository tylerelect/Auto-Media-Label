// Local, sandboxed Apple-framework helper. CLI modes emit bounded structured
// results; Rust owns artifact publication, validation, and job cancellation.
import Foundation
import ImageIO
import Vision
import Metal
import SoundAnalysis
import CoreMedia
import AVFoundation
import CoreImage
import CoreVideo
import CryptoKit
import UniformTypeIdentifiers
import CoreML
import CoreText

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8)); exit(1)
}
private func describeError(_ error: Error, depth: Int = 0) -> String {
    let native = error as NSError
    var detail = "\(native.domain) code \(native.code): \(native.localizedDescription)"
    if depth < 4, let underlying = native.userInfo[NSUnderlyingErrorKey] as? Error {
        detail += "; underlying: " + describeError(underlying, depth: depth + 1)
    }
    return detail
}
final class Observer: NSObject, SNResultsObserving {
    var error: Error?
    var complete = false
    func request(_ request: SNRequest, didProduce result: SNResult) {
        guard let result = result as? SNClassificationResult else { return }
        for label in result.classifications.prefix(12) {
            let value: [String: Any] = ["start": CMTimeGetSeconds(result.timeRange.start), "duration": CMTimeGetSeconds(result.timeRange.duration), "label": label.identifier, "confidence": label.confidence]
            do { let data = try JSONSerialization.data(withJSONObject: value); FileHandle.standardOutput.write(data); FileHandle.standardOutput.write(Data([10])) }
            catch { self.error = error }
        }
    }
    func request(_ request: SNRequest, didFailWithError error: Error) { self.error = error }
    func requestDidComplete(_ request: SNRequest) { complete = true }
}
private struct Detection: Encodable {
    let label: String
    let score: Float
}

private struct VisualFrame: Encodable {
    let objects: [Detection]
    let text: [Detection]
}

private struct VisionReport: Encodable {
    let frames: [VisualFrame]
    let classifier_available: Bool
    let ocr_available: Bool
    let os_version: String
    let classifier_revision: Int
    let ocr_revision: Int
}

private func analyzeImages(_ paths: [String]) throws -> VisionReport {
    enum ImageError: Error { case invalidImage }
    let classifier = VNClassifyImageRequest()
    let ocr = VNRecognizeTextRequest()
    ocr.recognitionLevel = .fast
    ocr.usesLanguageCorrection = false
    var classifierAvailable = true
    var ocrAvailable = true
    let frames = try paths.map { path in
        try autoreleasepool {
            guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
                  let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
                throw ImageError.invalidImage
            }
            let handler = VNImageRequestHandler(cgImage: image, options: [:])
            if classifierAvailable {
                do { try handler.perform([classifier]) }
                catch { classifierAvailable = false }
            }
            if ocrAvailable {
                do { try handler.perform([ocr]) }
                catch { ocrAvailable = false }
            }
            return VisualFrame(
                objects: (classifierAvailable ? classifier.results ?? [] : []).prefix(12).map {
                    Detection(label: String($0.identifier.prefix(256)), score: $0.confidence)
                },
                text: (ocrAvailable ? ocr.results ?? [] : []).prefix(32).compactMap {
                    guard let candidate = $0.topCandidates(1).first else { return nil }
                    return Detection(label: String(candidate.string.prefix(512)), score: candidate.confidence)
                }
            )
        }
    }
    return VisionReport(frames: frames, classifier_available: classifierAvailable, ocr_available: ocrAvailable,
                        os_version: ProcessInfo.processInfo.operatingSystemVersionString,
                        classifier_revision: classifier.revision, ocr_revision: ocr.revision)
}


// Independent OCR mode: no object classifier or external model is invoked.
private struct OCRCandidate: Encodable {
    let label: String
    let score: Float
}
private struct OCRLine: Encodable {
    let label: String
    let normalized: String
    let score: Float
    let bbox: [Double]
    let alternatives: [OCRCandidate]
}
private struct OCRSample: Encodable {
    let requested_ms: Int64
    let timestamp_ms: Int64?
    let frame_id: Int64?
    let status: String
    let text: [OCRLine]
}
private struct OCRProfile: Encodable {
    let duration_ms: Double
    let expected_samples: Int64
    let sample_interval_ms: Int64
    let revision: Int
    let os_version: String
    let decoder: String
}
// CLI modes process requests serially; one encoder is sufficient for every JSONL row.
private let ocrEncoder = JSONEncoder()
private func emit<T: Encodable>(_ value: T) throws {
    FileHandle.standardOutput.write(try ocrEncoder.encode(value))
    FileHandle.standardOutput.write(Data([10]))
}
private func ocrRequest(corrected: Bool = false) -> VNRecognizeTextRequest {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    // Preserve handles, serial numbers and unusual spellings.
    request.usesLanguageCorrection = corrected
    // Automatic language detection can fail inside the Vision runtime (reader error 9).
    // Keep the supported default recognition languages and use the same request in every OCR path.
    if #available(macOS 13.0, *) { request.automaticallyDetectsLanguage = false }
    return request
}
private func recognize(_ handler: VNImageRequestHandler, _ request: VNRecognizeTextRequest) throws -> [OCRLine] {
    let completed: VNRecognizeTextRequest
    do {
        try handler.perform([request])
        completed = request
    } catch {
        let primary = error
        // A fresh request avoids retaining a failed GPU/ANE compilation graph.
        let fallback = ocrRequest(corrected: request.usesLanguageCorrection)
        fallback.revision = request.revision
        if #available(macOS 14.0, *) {
            for (stage, devices) in try fallback.supportedComputeStageDevices {
                guard let cpu = devices.first(where: { if case .cpu = $0 { return true }; return false }) else { throw error }
                fallback.setComputeDevice(cpu, for: stage)
            }
        } else {
            fallback.usesCPUOnly = true
        }
        do { try handler.perform([fallback]) }
        catch {
            throw NSError(domain: "MediaLabel.OCR", code: 1, userInfo: [NSLocalizedDescriptionKey: "Vision revision \(request.revision) automatic compute failed: \(describeError(primary)); CPU fallback failed: \(describeError(error))", NSUnderlyingErrorKey: error])
        }
        completed = fallback
    }
    return (completed.results ?? []).compactMap { result in
        let candidates = result.topCandidates(3)
        guard let best = candidates.first, !best.string.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        let box = result.boundingBox
        return OCRLine(label: best.string, normalized: best.string.precomposedStringWithCanonicalMapping, score: best.confidence,
                       bbox: [Double(box.minX), Double(box.minY), Double(box.width), Double(box.height)],
                       alternatives: candidates.dropFirst().map { OCRCandidate(label: $0.string, score: $0.confidence) })
    }
}
// Match corrected and literal readings spatially. Keep the literal spelling as an
// alternative, especially for handles and identifiers. Unmatched literal lines survive.
private func recognizeBoth(_ handler: VNImageRequestHandler, _ raw: VNRecognizeTextRequest,
                           _ corrected: VNRecognizeTextRequest?) throws -> [OCRLine] {
    let literal = try recognize(handler, raw)
    guard let corrected = corrected else { return literal }
    let natural = try recognize(handler, corrected)
    var remaining = literal
    var output = [OCRLine]()
    for line in natural {
        let a = CGRect(x: line.bbox[0], y: line.bbox[1], width: line.bbox[2], height: line.bbox[3])
        guard let index = remaining.firstIndex(where: { candidate in
            let b = CGRect(x: candidate.bbox[0], y: candidate.bbox[1], width: candidate.bbox[2], height: candidate.bbox[3])
            let overlap = a.intersection(b)
            return !overlap.isNull && overlap.width * overlap.height >= 0.5 * max(a.width * a.height, b.width * b.height)
        }) else { output.append(line); continue }
        let other = remaining.remove(at: index)
        var seen = Set([line.label])
        let choices = ([OCRCandidate(label: other.label, score: other.score)] + line.alternatives + other.alternatives)
            .filter { seen.insert($0.label).inserted }
        output.append(OCRLine(label: line.label, normalized: line.normalized, score: line.score, bbox: line.bbox, alternatives: Array(choices.prefix(2))))
    }
    return output + remaining
}
private func pixelDigest(_ pixel: CVPixelBuffer) -> SHA256.Digest? {
    guard CVPixelBufferLockBaseAddress(pixel, .readOnly) == kCVReturnSuccess else { return nil }
    defer { CVPixelBufferUnlockBaseAddress(pixel, .readOnly) }
    guard let base = CVPixelBufferGetBaseAddress(pixel), CVPixelBufferGetPixelFormatType(pixel) == kCVPixelFormatType_32BGRA else { return nil }
    let width = CVPixelBufferGetWidth(pixel) * 4
    let height = CVPixelBufferGetHeight(pixel)
    let stride = CVPixelBufferGetBytesPerRow(pixel)
    guard width <= stride else { return nil }
    var hash = SHA256()
    // Include dimensions, exclude stride padding, and never conflate approximate matches.
    let dimensions = [UInt64(width), UInt64(height)]
    dimensions.withUnsafeBytes { hash.update(bufferPointer: $0) }
    if stride == width {
        // Tightly packed frames can be hashed in one call, without row copies.
        hash.update(bufferPointer: UnsafeRawBufferPointer(start: base, count: width * height))
    } else {
        for row in 0..<height { hash.update(bufferPointer: UnsafeRawBufferPointer(start: base.advanced(by: row * stride), count: width)) }
    }
    return hash.finalize()
}
private enum VideoOCRError: Error { case unsupportedVideo, invalidTiming, decodeFailed }
// A deterministic in-memory recognition exercise for readiness diagnostics.
private func ocrSmoke(_ variant: Int) throws {
    let width = 960 + variant * 64, height = 300 + variant * 16
    guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                  bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { throw VideoOCRError.decodeFailed }
    context.setFillColor(CGColor(gray: 0, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    let phrase = "MEDIA LABEL 123"
    let attributes: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): CTFontCreateWithName("Helvetica" as CFString, CGFloat(80 + variant * 3), nil),
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(gray: 1, alpha: 1)
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: phrase, attributes: attributes))
    context.textPosition = CGPoint(x: 60, y: 120)
    CTLineDraw(line, context)
    guard let image = context.makeImage() else { throw VideoOCRError.decodeFailed }
    let raw = ocrRequest()
    let lines = try recognizeBoth(VNImageRequestHandler(cgImage: image, options: [:]), raw, ocrRequest(corrected: true))
    let recognized = lines.map(\.normalized).joined(separator: " ").uppercased()
    guard recognized.contains(phrase) else { throw VideoOCRError.decodeFailed }
    struct Smoke: Encodable { let recognized: Bool; let revision: Int; let lines: Int }
    try emit(Smoke(recognized: true, revision: raw.revision, lines: lines.count))
}
private func recognizeVideo(_ path: String, correction: Bool, interval: Int64, sourceExtension: String? = nil) throws {
    var options: [String: Any] = [AVURLAssetPreferPreciseDurationAndTimingKey: true]
    // The immutable cache uses source.video; AVFoundation needs the actual container type.
    if #available(macOS 14.0, *), let ext = sourceExtension,
       let mime = UTType(filenameExtension: ext)?.preferredMIMEType {
        options[AVURLAssetOverrideMIMETypeKey] = mime
    }
    let asset = AVURLAsset(url: URL(fileURLWithPath: path), options: options)
    guard let track = asset.tracks(withMediaType: .video).first else { throw VideoOCRError.unsupportedVideo }
    // The video timeline ends with the video track, even when audio runs longer.
    let trackEnd = CMTimeRangeGetEnd(track.timeRange)
    // Track metadata is constant for this reader; never reload it per sample.
    let transform = track.preferredTransform
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA])
    output.alwaysCopiesSampleData = false
    guard reader.canAdd(output) else { throw VideoOCRError.unsupportedVideo }
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? VideoOCRError.decodeFailed }
    let request = ocrRequest()
    let corrected = correction ? ocrRequest(corrected: true) : nil
    var current: CMSampleBuffer? = nil
    var decodeTime = 0.0
    var recognitionTime = 0.0
    func readFrame() -> CMSampleBuffer? {
        let start = ProcessInfo.processInfo.systemUptime
        let frame = autoreleasepool { output.copyNextSampleBuffer() }
        decodeTime += ProcessInfo.processInfo.systemUptime - start
        return frame
    }
    var next = readFrame()
    guard let firstPTS = next.map({ CMSampleBufferGetPresentationTimeStamp($0) }), firstPTS.isNumeric else {
        throw VideoOCRError.invalidTiming
    }
    let origin = track.segments.first(where: { !$0.isEmpty })
        .flatMap { $0.timeMapping.target.start.isNumeric ? $0.timeMapping.target.start : nil } ?? firstPTS
    let duration = CMTimeGetSeconds(trackEnd.isNumeric ? CMTimeSubtract(trackEnd, origin) : asset.duration)
    guard duration.isFinite, duration > 0, duration <= 31_536_000 else { throw VideoOCRError.invalidTiming }
    let count = Int64(ceil((duration * 1000) / Double(interval)))
    try emit(OCRProfile(duration_ms: duration * 1000, expected_samples: count, sample_interval_ms: interval, revision: request.revision,
                        os_version: ProcessInfo.processInfo.operatingSystemVersionString, decoder: "avfoundation"))
    var frameId: Int64 = -1
    var cachedId: Int64 = -2
    var cached: [OCRLine] = []
    var cachedDigest: SHA256.Digest? = nil
    var lastPTS: CMTime? = nil
    for slot in 0..<count {
        try autoreleasepool {
            let relativeTarget = CMTime(value: slot * interval, timescale: 1000)
            let target = CMTimeAdd(origin, relativeTarget)
            while let frame = next {
                let pts = CMSampleBufferGetPresentationTimeStamp(frame)
                guard pts.isNumeric, lastPTS.map({ CMTimeCompare(pts, $0) >= 0 }) ?? true else { throw VideoOCRError.invalidTiming }
                if CMTimeCompare(pts, target) > 0 { break }
                lastPTS = pts
                current = frame
                frameId += 1
                next = readFrame()
            }
            var usable = false
            if let frame = current {
                let pts = CMSampleBufferGetPresentationTimeStamp(frame)
                let frameDuration = CMSampleBufferGetDuration(frame)
                // Match the Rust fallback: never bridge an explicit gap or extend
                // beyond the next frame's presentation boundary.
                let explicitEnd: CMTime? = frameDuration.isNumeric && CMTimeCompare(frameDuration, .zero) > 0
                    ? CMTimeAdd(pts, frameDuration) : nil
                let nextPTS = next.map { CMSampleBufferGetPresentationTimeStamp($0) }
                var boundaries = [explicitEnd, nextPTS, trackEnd.isNumeric ? trackEnd : nil].compactMap { $0 }
                boundaries = boundaries.filter { $0.isNumeric }
                let end = boundaries.min { CMTimeCompare($0, $1) < 0 }
                usable = (end.map { CMTimeCompare(target, $0) < 0 } ?? false) || CMTimeCompare(target, pts) == 0
            }
            if usable, let frame = current, let pixel = CMSampleBufferGetImageBuffer(frame) {
                let pts = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(frame))
                let relativePTS = CMTimeGetSeconds(CMTimeSubtract(CMSampleBufferGetPresentationTimeStamp(frame), origin))
                guard pts.isFinite, relativePTS.isFinite, relativePTS >= 0 else { throw VideoOCRError.invalidTiming }
                if frameId != cachedId {
                    let digest = pixelDigest(pixel)
                    if digest == nil || digest != cachedDigest {
                        let start = ProcessInfo.processInfo.systemUptime
                        // Vision accepts the decoded CVPixelBuffer directly. Preserve
                        // the existing CI transform path for rotated/mirrored media.
                        let handler: VNImageRequestHandler
                        if transform.isIdentity {
                            handler = VNImageRequestHandler(cvPixelBuffer: pixel, options: [:])
                        } else {
                            let image = CIImage(cvPixelBuffer: pixel).transformed(by: transform)
                            let translated = image.transformed(by: CGAffineTransform(translationX: -image.extent.minX, y: -image.extent.minY))
                            handler = VNImageRequestHandler(ciImage: translated, options: [:])
                        }
                        cached = try recognizeBoth(handler, request, corrected)
                        recognitionTime += ProcessInfo.processInfo.systemUptime - start
                    }
                    cachedDigest = digest
                    cachedId = frameId
                }
                try emit(OCRSample(requested_ms: slot * interval, timestamp_ms: Int64((relativePTS * 1000).rounded()), frame_id: frameId, status: "ok", text: cached))
            } else {
                try emit(OCRSample(requested_ms: slot * interval, timestamp_ms: nil, frame_id: nil, status: "missing", text: []))
            }
        }
    }
    // Decode through EOF to detect late decoder failures, not just sampled frames.
    current = nil
    next = nil
    while autoreleasepool(invoking: { readFrame() != nil }) {}
    guard reader.status == .completed else { throw reader.error ?? VideoOCRError.decodeFailed }
    try emit(OCRCompletion(completed: true, decode_ms: decodeTime * 1000, recognition_ms: recognitionTime * 1000))
}
private struct OCRCompletion: Encodable {
    let completed: Bool
    let decode_ms: Double
    let recognition_ms: Double
}
private func recognizeOCRImage(_ path: String, correction: Bool) throws {
    try emit(recognizeFile(path, ocrRequest(), correction ? ocrRequest(corrected: true) : nil))
}
private func stillImageSource(_ path: String) throws -> (CGImageSource, [String: Any], Int, Int) {
    let url = URL(fileURLWithPath: path)
    let values = try url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
    guard values.isRegularFile == true, let size = values.fileSize, size > 0, size <= 128 * 1024 * 1024,
          let source = CGImageSourceCreateWithURL(url as CFURL, nil), CGImageSourceGetCount(source) == 1,
          let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [String: Any],
          let width = props[kCGImagePropertyPixelWidth as String] as? Int,
          let height = props[kCGImagePropertyPixelHeight as String] as? Int else { throw VideoOCRError.unsupportedVideo }
    _ = try rawFrameSize(width, height)
    guard let type = CGImageSourceGetType(source),
          ["public.png", "public.jpeg", "public.heic", "public.heif", "public.tiff", "org.webmproject.webp", "public.webp"].contains(type as String) else { throw VideoOCRError.unsupportedVideo }
    return (source, props, width, height)
}
private func recognizeFile(_ path: String, _ raw: VNRecognizeTextRequest,
                           _ corrected: VNRecognizeTextRequest?) throws -> [OCRLine] {
    let (source, props, width, height) = try stillImageSource(path)
    guard let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
          image.width == width, image.height == height else { throw VideoOCRError.decodeFailed }
    let orientation = CGImagePropertyOrientation(rawValue: props[kCGImagePropertyOrientation as String] as? UInt32 ?? 1) ?? .up
    return try recognizeBoth(VNImageRequestHandler(cgImage: image, orientation: orientation, options: [:]), raw, corrected)
}
private func imageMetadata(_ path: String) throws {
    let (source, props, width, height) = try stillImageSource(path)
    guard CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete else {
        throw VideoOCRError.decodeFailed
    }
    let tiff = props[kCGImagePropertyTIFFDictionary as String] as? [String: Any] ?? [:]
    let exif = props[kCGImagePropertyExifDictionary as String] as? [String: Any] ?? [:]
    let png = props[kCGImagePropertyPNGDictionary as String] as? [String: Any] ?? [:]
    let camera = [kCGImagePropertyTIFFMake, kCGImagePropertyTIFFModel].contains {
        guard let value = tiff[$0 as String] as? String else { return false }
        return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    } || exif[kCGImagePropertyExifExposureTime as String] != nil
      || exif[kCGImagePropertyExifFocalLength as String] != nil
    let textFields = [tiff[kCGImagePropertyTIFFSoftware as String],
                      tiff[kCGImagePropertyTIFFImageDescription as String],
                      png["Description"], png["Software"]]
    let screenshot = textFields.compactMap { $0 as? String }.contains {
        let text = $0.lowercased()
        return ["screenshot", "screen shot", "screen capture", "screencapture"].contains { text.contains($0) }
    }
    struct Metadata: Encodable {
        let width: Int
        let height: Int
        let camera_metadata: Bool
        let screenshot_metadata: Bool
    }
    try emit(Metadata(width: width, height: height, camera_metadata: camera, screenshot_metadata: screenshot))
}
private func recognizeOCRFileStream(correction: Bool) throws {
    let raw = ocrRequest()
    let corrected = correction ? ocrRequest(corrected: true) : nil
    while let line = readLine() {
        try autoreleasepool {
            guard line.utf8.count <= 64 * 1024 else { throw VideoOCRError.decodeFailed }
            let path = try JSONDecoder().decode(String.self, from: Data(line.utf8))
            try emit(recognizeFile(path, raw, corrected))
        }
    }
}

// FFmpeg fallback supplies exactly one original-resolution BGRA frame via stdin.
// No PNG, temporary file, or network access is required.
private func rawFrameSize(_ width: Int, _ height: Int) throws -> Int {
    guard width > 0, height > 0, width <= 16384, height <= 16384,
          width * height * 4 <= 128 * 1024 * 1024 else { throw VideoOCRError.unsupportedVideo }
    return width * height * 4
}
// FileHandle can return short reads, particularly on pipes. An incomplete
// record is a failure; only EOF before a new header is graceful shutdown.
private func readRawBytes(_ size: Int, allowEOF: Bool = false) throws -> Data? {
    var data = Data()
    data.reserveCapacity(size)
    while data.count < size {
        let chunk = FileHandle.standardInput.readData(ofLength: min(1024 * 1024, size - data.count))
        if chunk.isEmpty {
            if allowEOF && data.isEmpty { return nil }
            throw VideoOCRError.decodeFailed
        }
        data.append(chunk)
    }
    return data
}
private func recognizeRawFrame(_ data: Data, _ width: Int, _ height: Int,
                               _ request: VNRecognizeTextRequest, _ corrected: VNRecognizeTextRequest?) throws -> [OCRLine] {
    guard data.count == (try rawFrameSize(width, height)),
          let provider = CGDataProvider(data: data as CFData),
          let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                              bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue).union(.byteOrder32Little),
                              provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent) else { throw VideoOCRError.decodeFailed }
    return try recognizeBoth(VNImageRequestHandler(cgImage: image, options: [:]), request, corrected)
}
private func recognizeRawOCRImage(_ width: Int, _ height: Int, correction: Bool) throws {
    let size = try rawFrameSize(width, height)
    guard let data = try readRawBytes(size), FileHandle.standardInput.readData(ofLength: 1).isEmpty else { throw VideoOCRError.decodeFailed }
    try emit(recognizeRawFrame(data, width, height, ocrRequest(), correction ? ocrRequest(corrected: true) : nil))
}
// Protocol 2: each frame begins with two big-endian u32 dimensions, followed
// by exactly width*height*4 BGRA bytes. One JSONL response per request. Keep
// both Vision requests warm; only one frame is in flight and no files are written.
private func recognizeRawOCRStream(correction: Bool) throws {
    let request = ocrRequest()
    let corrected = correction ? ocrRequest(corrected: true) : nil
    while true {
        let hasFrame = try autoreleasepool { () -> Bool in
            guard let header = try readRawBytes(8, allowEOF: true) else { return false }
            let bytes = Array(header)
            func dimension(_ offset: Int) -> Int {
                bytes[offset..<(offset + 4)].reduce(0) { ($0 << 8) | Int($1) }
            }
            let width = dimension(0), height = dimension(4)
            let size = try rawFrameSize(width, height)
            guard let data = try readRawBytes(size) else { throw VideoOCRError.decodeFailed }
            try emit(recognizeRawFrame(data, width, height, request, corrected))
            return true
        }
        if !hasFrame { return }
    }
}

let args = Array(CommandLine.arguments.dropFirst())
let mode = args.first ?? ""
switch mode {
case "thermal":
    switch ProcessInfo.processInfo.thermalState {
    case .nominal: print("nominal")
    case .fair: print("fair")
    case .serious: print("serious")
    case .critical: print("critical")
    @unknown default: print("unknown")
    }
case "metal":
    guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue(), let buffer = device.makeBuffer(length: 4, options: .storageModeShared), let command = queue.makeCommandBuffer(), let blit = command.makeBlitCommandEncoder() else { fail("Metal initialization failed") }
    blit.fill(buffer: buffer, range: 0..<4, value: 0xA5)
    blit.endEncoding(); command.commit(); command.waitUntilCompleted()
    guard command.status == .completed, buffer.contents().load(as: UInt32.self) == 0xA5A5A5A5 else { fail("Metal command failed") }
    print("Metal verified: \(device.name)")
case "sound", "analyze":
    guard #available(macOS 12.0, *) else { fail("macOS 12+ required") }
    do {
        let request = try SNClassifySoundRequest(classifierIdentifier: .version1)
        guard !request.knownClassifications.isEmpty else { fail("Classifier label inventory empty") }
        if mode == "sound" { print("SoundAnalysis initialized: \(request.knownClassifications.count) labels") }
        else {
            guard args.count == 2 else { fail("analyze requires WAV path") }
            let analyzer = try SNAudioFileAnalyzer(url: URL(fileURLWithPath: args[1])); let observer = Observer()
            try analyzer.add(request, withObserver: observer)
            let profile: [String: Any] = ["classifier": "version1", "window_seconds": CMTimeGetSeconds(request.windowDuration), "overlap_factor": request.overlapFactor, "labels": request.knownClassifications.sorted()]
            let data = try JSONSerialization.data(withJSONObject: profile)
            FileHandle.standardOutput.write(data)
            FileHandle.standardOutput.write(Data([10]))
            analyzer.analyze()
            if let error = observer.error { fail("SoundAnalysis: \(error)") }
            guard observer.complete else { fail("SoundAnalysis did not complete") }
            print("{\"completed\":true}")
        }
    } catch { fail("SoundAnalysis: \(error)") }
case "image-metadata":
    guard args.count == 2 else { fail("image-metadata requires a local image") }
    do { try imageMetadata(args[1]) } catch { fail("Image metadata: \(error)") }
case "ocr-profile":
    let request = ocrRequest()
    struct OCRCapabilities: Encodable {
        let revision: Int
        let raw_frame_protocol = 2
        let image_file_protocol = 1
        let still_image_validation = 1
        let recognition_languages: [String]
        let automatically_detects_language = false
    }
    do { try emit(OCRCapabilities(revision: request.revision, recognition_languages: request.recognitionLanguages)) } catch { fail("OCR: \(error)") }
case "ocr-smoke":
    guard args.count <= 2, let variant = Int(args.count == 2 ? args[1] : "0"), (0...8).contains(variant) else { fail("ocr-smoke expects a synthetic variant 0–8") }
    do { try ocrSmoke(variant) } catch { fail("OCR recognition smoke: \(describeError(error))") }
case "video-ocr":
    guard (3...5).contains(args.count), ["raw", "corrected"].contains(args[2]),
          let interval = Int64(args.count >= 4 ? args[3] : "1000"), (100...60000).contains(interval)
    else { fail("video-ocr requires a local video, raw/corrected mode and optional interval (100–60000 ms)") }
    do { try recognizeVideo(args[1], correction: args[2] == "corrected", interval: interval, sourceExtension: args.count == 5 ? args[4] : nil) } catch { fail("Video OCR: \(describeError(error))") }
case "ocr-raw-stream":
    guard args.count == 2, ["raw", "corrected"].contains(args[1]) else { fail("ocr-raw-stream requires raw/corrected mode") }
    do { try recognizeRawOCRStream(correction: args[1] == "corrected") } catch { fail("Raw video OCR: \(describeError(error))") }
case "ocr-raw":
    guard args.count == 4, let width = Int(args[1]), let height = Int(args[2]), ["raw", "corrected"].contains(args[3]) else { fail("ocr-raw requires width height raw/corrected") }
    do { try recognizeRawOCRImage(width, height, correction: args[3] == "corrected") } catch { fail("Raw image OCR: \(describeError(error))") }
case "ocr-image-stream":
    guard args.count == 2, ["raw", "corrected"].contains(args[1]) else { fail("ocr-image-stream requires raw/corrected mode") }
    do { try recognizeOCRFileStream(correction: args[1] == "corrected") } catch { fail("File OCR stream: \(describeError(error))") }
case "ocr-image":
    guard args.count == 3, ["raw", "corrected"].contains(args[2]) else { fail("ocr-image requires a local image and raw/corrected mode") }
    do { try recognizeOCRImage(args[1], correction: args[2] == "corrected") } catch { fail("Image OCR: \(describeError(error))") }
case "vision":
    guard #available(macOS 12.0, *) else { fail("Vision requires macOS 12+") }
    guard (2...7).contains(args.count) else { fail("vision requires one to six local images") }
    do {
        let report = try analyzeImages(Array(args.dropFirst()))
        let encoded = try JSONEncoder().encode(report)
        FileHandle.standardOutput.write(encoded)
        FileHandle.standardOutput.write(Data([10]))
    } catch { fail("Vision: \(error)") }
default: fail("Use metal, sound, analyze <wav>, vision <image> ..., video-ocr <video>, ocr-image <image>, ocr-raw <width> <height>, ocr-raw-stream <raw|corrected>, image-metadata <image>, ocr-smoke [0–8], or ocr-profile")
}
