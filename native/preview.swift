import AppKit
import AVKit

// All entry points run on the application's main thread.
private final class Preview {
    let view = AVPlayerView(frame: .zero)
    let player: AVPlayer
    init(parent: NSView, path: String) {
        player = AVPlayer(url: URL(fileURLWithPath: path))
        view.player = player
        view.controlsStyle = .inline
        view.videoGravity = .resizeAspect
        parent.addSubview(view)
        player.play()
    }
    func close() {
        player.pause()
        view.player = nil
        view.removeFromSuperview()
    }
}

@_cdecl("ml_preview_create")
public func previewCreate(_ parent: UnsafeMutableRawPointer?, _ path: UnsafePointer<CChar>?) -> UnsafeMutableRawPointer? {
    guard Thread.isMainThread, let parent, let path else { return nil }
    let view = Unmanaged<NSView>.fromOpaque(parent).takeUnretainedValue()
    let preview = Preview(parent: view, path: String(cString: path))
    return Unmanaged.passRetained(preview).toOpaque()
}

@_cdecl("ml_preview_frame")
public func previewFrame(_ handle: UnsafeMutableRawPointer?, _ x: Double, _ y: Double, _ w: Double, _ h: Double, _ hidden: Int32) {
    guard Thread.isMainThread, let handle else { return }
    let preview = Unmanaged<Preview>.fromOpaque(handle).takeUnretainedValue()
    guard let parent = preview.view.superview else { return }
    let bounds = parent.bounds
    let height = bounds.height * h
    let top = bounds.height * y
    let originY = parent.isFlipped ? bounds.minY + top : bounds.maxY - top - height
    preview.view.frame = NSRect(x: bounds.minX + bounds.width * x, y: originY,
                                width: bounds.width * w, height: height)
    preview.view.isHidden = hidden != 0
}

@_cdecl("ml_preview_seek")
public func previewSeek(_ handle: UnsafeMutableRawPointer?, _ milliseconds: UInt64) {
    guard Thread.isMainThread, let handle else { return }
    let preview = Unmanaged<Preview>.fromOpaque(handle).takeUnretainedValue()
    preview.player.seek(to: CMTime(value: Int64(clamping: milliseconds), timescale: 1000),
                        toleranceBefore: .zero, toleranceAfter: .zero)
}

@_cdecl("ml_preview_play")
public func previewPlay(_ handle: UnsafeMutableRawPointer?) {
    guard Thread.isMainThread, let handle else { return }
    Unmanaged<Preview>.fromOpaque(handle).takeUnretainedValue().player.play()
}

@_cdecl("ml_preview_position")
public func previewPosition(_ handle: UnsafeMutableRawPointer?) -> UInt64 {
    guard Thread.isMainThread, let handle else { return 0 }
    let seconds = Unmanaged<Preview>.fromOpaque(handle).takeUnretainedValue().player.currentTime().seconds
    guard seconds.isFinite, seconds > 0, seconds < Double(UInt64.max / 1000) else { return 0 }
    return UInt64(seconds * 1000)
}

@_cdecl("ml_preview_close")
public func previewClose(_ handle: UnsafeMutableRawPointer?) {
    guard Thread.isMainThread, let handle else { return }
    let preview = Unmanaged<Preview>.fromOpaque(handle).takeRetainedValue()
    preview.close()
}
