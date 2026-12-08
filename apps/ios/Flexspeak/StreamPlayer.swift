import AVFoundation
import AVKit
import CoreMedia
import Observation
import UIKit

/// The view a watched stream is drawn in. Its display layer is turned with the picture when
/// the publisher's device is held sideways.
final class VideoView: UIView {
    let display = AVSampleBufferDisplayLayer()
    /// How far the picture is turned, in degrees.
    var rotation: CGFloat = 0 {
        didSet { if rotation != oldValue { setNeedsLayout() } }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        display.videoGravity = .resizeAspect
        layer.addSublayer(display)
        backgroundColor = .black
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("Not made from a storyboard") }

    override func layoutSubviews() {
        super.layoutSubviews()
        let sideways = Int(rotation.rounded()) % 180 != 0
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        display.setAffineTransform(.identity)
        display.bounds = CGRect(
            x: 0, y: 0,
            width: sideways ? bounds.height : bounds.width,
            height: sideways ? bounds.width : bounds.height
        )
        display.position = CGPoint(x: bounds.midX, y: bounds.midY)
        display.setAffineTransform(CGAffineTransform(rotationAngle: rotation * .pi / 180))
        CATransaction.commit()
    }
}

/// Shows a watched stream. The decoder's pictures are copied straight into pixel buffers the
/// display takes as they are (NV12), off the main thread, so a large stream costs no conversion
/// to RGB and keeps playing in Picture in Picture while the app is behind others.
@Observable
final class StreamPlayer: NSObject, AVPictureInPictureSampleBufferPlaybackDelegate,
    AVPictureInPictureControllerDelegate {
    @ObservationIgnored let view = VideoView()
    /// A picture has arrived and is on screen.
    var hasPicture = false
    var pictureInPicturePossible = false
    var pictureInPictureActive = false

    @ObservationIgnored private let queue = DispatchQueue(label: "io.zirkumflex.flexspeak.stream", qos: .userInteractive)
    @ObservationIgnored private var timer: DispatchSourceTimer?
    @ObservationIgnored private var pool: CVPixelBufferPool?
    @ObservationIgnored private var poolSize: (UInt32, UInt32) = (0, 0)
    @ObservationIgnored private var pip: AVPictureInPictureController?
    @ObservationIgnored private var possible: NSKeyValueObservation?
    @ObservationIgnored private var shown = false

    /// Starts drawing the stream in `slot`. `session` must stay alive until `stop` has returned.
    func start(session: OpaquePointer, slot: Int) {
        stop()
        hasPicture = false
        let display = view.display
        display.sampleBufferRenderer.flush()
        if pip == nil, AVPictureInPictureController.isPictureInPictureSupported() {
            let controller = AVPictureInPictureController(contentSource: .init(
                sampleBufferDisplayLayer: display, playbackDelegate: self
            ))
            // Leaving the app while watching carries the stream along.
            controller.canStartPictureInPictureAutomaticallyFromInline = true
            controller.delegate = self
            possible = controller.observe(\.isPictureInPicturePossible, options: [.initial, .new]) { [weak self] controller, _ in
                let value = controller.isPictureInPicturePossible
                DispatchQueue.main.async { self?.pictureInPicturePossible = value }
            }
            pip = controller
        }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        // Twice a 30 fps stream's rate, so a picture never waits a whole frame.
        timer.schedule(deadline: .now(), repeating: .milliseconds(16), leeway: .milliseconds(2))
        timer.setEventHandler { [weak self] in
            self?.draw(session: session, slot: UInt(slot), on: display)
        }
        self.timer = timer
        timer.resume()
    }

    /// Stops drawing. Nothing touches the session once this has returned.
    func stop() {
        guard let timer else { return }
        timer.cancel()
        self.timer = nil
        // A frame being copied finishes first.
        queue.sync {}
        shown = false
        if pip?.isPictureInPictureActive == true { pip?.stopPictureInPicture() }
        hasPicture = false
    }

    func togglePictureInPicture() {
        guard let pip else { return }
        if pip.isPictureInPictureActive {
            pip.stopPictureInPicture()
        } else {
            pip.startPictureInPicture()
        }
    }

    /// Runs on the frame queue.
    private func draw(session: OpaquePointer, slot: UInt, on display: AVSampleBufferDisplayLayer) {
        var width: UInt32 = 0
        var height: UInt32 = 0
        var rotation: Float = 0
        guard flexspeak_frame_peek(session, slot, &width, &height, &rotation), width > 0, height > 0 else { return }
        if pool == nil || poolSize != (width, height) {
            let attributes: [CFString: Any] = [
                kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                kCVPixelBufferWidthKey: Int(width),
                kCVPixelBufferHeightKey: Int(height),
                kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
            ]
            var made: CVPixelBufferPool?
            CVPixelBufferPoolCreate(nil, nil, attributes as CFDictionary, &made)
            pool = made
            poolSize = (width, height)
        }
        guard let pool else { return }
        var buffer: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer)
        guard let buffer else { return }
        CVPixelBufferLockBaseAddress(buffer, [])
        let copied: Bool = {
            guard let y = CVPixelBufferGetBaseAddressOfPlane(buffer, 0),
                  let uv = CVPixelBufferGetBaseAddressOfPlane(buffer, 1) else { return false }
            let yStride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
            let uvStride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1)
            return flexspeak_frame_nv12(
                session, slot, width, height,
                y.assumingMemoryBound(to: UInt8.self), UInt32(yStride),
                UInt(yStride * CVPixelBufferGetHeightOfPlane(buffer, 0)),
                uv.assumingMemoryBound(to: UInt8.self), UInt32(uvStride),
                UInt(uvStride * CVPixelBufferGetHeightOfPlane(buffer, 1))
            )
        }()
        CVPixelBufferUnlockBaseAddress(buffer, [])
        guard copied else { return }
        // What the desktop's own conversion assumes: BT.601, video range.
        CVBufferSetAttachment(buffer, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4, .shouldPropagate)
        var format: CMVideoFormatDescription?
        CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: buffer, formatDescriptionOut: &format)
        guard let format else { return }
        var timing = CMSampleTimingInfo(
            duration: .invalid, presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()),
            decodeTimeStamp: .invalid
        )
        var sample: CMSampleBuffer?
        CMSampleBufferCreateReadyWithImageBuffer(
            allocator: nil, imageBuffer: buffer, formatDescription: format, sampleTiming: &timing,
            sampleBufferOut: &sample
        )
        guard let sample else { return }
        // A live picture is shown as soon as it is there, not at its timestamp.
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
           CFArrayGetCount(attachments) > 0 {
            let first = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(
                first, Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                Unmanaged.passUnretained(kCFBooleanTrue).toOpaque()
            )
        }
        let renderer = display.sampleBufferRenderer
        if renderer.status == .failed { renderer.flush() }
        renderer.enqueue(sample)
        let turned = CGFloat(rotation)
        if !shown || view.rotation != turned {
            shown = true
            DispatchQueue.main.async { [weak self] in
                self?.view.rotation = turned
                self?.hasPicture = true
            }
        }
    }

    // A stream is live: it can't be paused or skipped through, and has no length.

    func pictureInPictureController(_ controller: AVPictureInPictureController, setPlaying playing: Bool) {}

    func pictureInPictureControllerTimeRangeForPlayback(_ controller: AVPictureInPictureController) -> CMTimeRange {
        CMTimeRange(start: .negativeInfinity, duration: .positiveInfinity)
    }

    func pictureInPictureControllerIsPlaybackPaused(_ controller: AVPictureInPictureController) -> Bool {
        false
    }

    func pictureInPictureController(
        _ controller: AVPictureInPictureController, didTransitionToRenderSize newRenderSize: CMVideoDimensions
    ) {}

    func pictureInPictureController(
        _ controller: AVPictureInPictureController, skipByInterval skipInterval: CMTime,
        completion completionHandler: @escaping () -> Void
    ) {
        completionHandler()
    }

    func pictureInPictureControllerDidStartPictureInPicture(_ controller: AVPictureInPictureController) {
        pictureInPictureActive = true
    }

    func pictureInPictureControllerDidStopPictureInPicture(_ controller: AVPictureInPictureController) {
        pictureInPictureActive = false
    }

    func pictureInPictureController(
        _ controller: AVPictureInPictureController,
        restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping (Bool) -> Void
    ) {
        completionHandler(true)
    }
}
