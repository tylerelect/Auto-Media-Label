import Foundation
import ImageIO
import Vision
import Metal
import SoundAnalysis
import CoreMedia
import AVFoundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8)); exit(1)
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

private func recognizedText(_ request: VNRecognizeTextRequest) -> [Detection] {
    (request.results ?? []).prefix(32).compactMap {
        guard let candidate = $0.topCandidates(1).first else { return nil }
        return Detection(label: String(candidate.string.prefix(512)), score: candidate.confidence)
    }
}

private struct OCRSecond: Encodable {
    let timestamp_ms: Int64
    let text: [Detection]
}

private func analyzeSecondFrames(_ path: String) throws {
    enum OCRError: Error { case missingVideo, cannotDecode, invalidTimestamp }
    let asset = AVURLAsset(url: URL(fileURLWithPath: path))
    guard let track = asset.tracks(withMediaType: .video).first else { throw OCRError.missingVideo }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
        kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA
    ])
    output.alwaysCopiesSampleData = false
    guard reader.canAdd(output) else { throw OCRError.cannotDecode }
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? OCRError.cannotDecode }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .fast
    request.usesLanguageCorrection = false
    let encoder = JSONEncoder()
    encoder.outputFormatting = .sortedKeys
    var second: Int64 = 0
    while try autoreleasepool(invoking: {
        guard let sample = output.copyNextSampleBuffer() else { return false }
        guard CMTimeCompare(CMSampleBufferGetPresentationTimeStamp(sample),
                            CMTime(value: second, timescale: 1)) == 0,
              let image = CMSampleBufferGetImageBuffer(sample) else {
            throw OCRError.invalidTimestamp
        }
        try VNImageRequestHandler(cvPixelBuffer: image, options: [:]).perform([request])
        let row = OCRSecond(timestamp_ms: second * 1000, text: recognizedText(request))
        FileHandle.standardOutput.write(try encoder.encode(row) + Data([10]))
        second += 1
        return true
    }) {}
    guard reader.status == .completed, second > 0 else {
        throw reader.error ?? OCRError.cannotDecode
    }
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
                text: ocrAvailable ? recognizedText(ocr) : []
            )
        }
    }
    return VisionReport(frames: frames, classifier_available: classifierAvailable, ocr_available: ocrAvailable,
                        os_version: ProcessInfo.processInfo.operatingSystemVersionString,
                        classifier_revision: classifier.revision, ocr_revision: ocr.revision)
}

let args = Array(CommandLine.arguments.dropFirst())
let mode = args.first ?? ""
switch mode {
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
case "vision":
    guard #available(macOS 12.0, *) else { fail("Vision requires macOS 12+") }
    guard (2...7).contains(args.count) else { fail("vision requires one to six local images") }
    do {
        let report = try analyzeImages(Array(args.dropFirst()))
        let encoded = try JSONEncoder().encode(report)
        FileHandle.standardOutput.write(encoded)
        FileHandle.standardOutput.write(Data([10]))
    } catch { fail("Vision: \(error)") }
case "ocr-seconds":
    guard args.count == 2 else { fail("ocr-seconds requires a local video sampled at one frame per second") }
    do { try analyzeSecondFrames(args[1]) }
    catch { fail("OCR: \(error)") }
default: fail("Use metal, sound, analyze <wav>, vision <image> ..., or ocr-seconds <video>")
}
