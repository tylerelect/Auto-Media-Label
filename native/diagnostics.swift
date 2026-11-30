import Foundation
import Metal
import SoundAnalysis
import CoreMedia

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8)); exit(1)
}
final class Observer: NSObject, SNResultsObserving {
    var error: Error?
    var complete = false
    func request(_ request: SNRequest, didProduce result: SNResult) {
        guard let result = result as? SNClassificationResult else { return }
        for label in result.classifications.prefix(5) {
            let value: [String: Any] = ["start": CMTimeGetSeconds(result.timeRange.start), "duration": CMTimeGetSeconds(result.timeRange.duration), "label": label.identifier, "confidence": label.confidence]
            do { let data = try JSONSerialization.data(withJSONObject: value); FileHandle.standardOutput.write(data); FileHandle.standardOutput.write(Data([10])) }
            catch { self.error = error }
        }
    }
    func request(_ request: SNRequest, didFailWithError error: Error) { self.error = error }
    func requestDidComplete(_ request: SNRequest) { complete = true }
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
            try analyzer.add(request, withObserver: observer); analyzer.analyze()
            if let error = observer.error { fail("SoundAnalysis: \(error)") }
            guard observer.complete else { fail("SoundAnalysis did not complete") }
            print("{\"completed\":true}")
        }
    } catch { fail("SoundAnalysis: \(error)") }
default: fail("Use metal, sound, or analyze <wav>")
}
