import AVFoundation
import CoreTransferable
import Foundation
import ImageIO
import Observation
import UIKit
import UniformTypeIdentifiers

// MARK: - Pipeline (pure, testable)

/// Prepares a picked image for the remote host: re-encode, downscale, strip
/// metadata, name it. Pure functions over bytes — the tests feed fixture
/// images straight in.
enum ImageAttachmentPipeline {

    /// Long side above which an image is downscaled. Screenshots carry text,
    /// so this stays generous: 2048 keeps UI text legible to an agent while
    /// remaining cellular-friendly (Claude downsamples past ~1568 anyway, so
    /// anything bigger is bytes the model never sees).
    static let maxPixelSize = 2048
    static let jpegQuality: CGFloat = 0.85

    struct Processed {
        let data: Data
        let filename: String
        /// Post-processing pixel size, for tests and the overlay caption.
        let pixelWidth: Int
        let pixelHeight: Int
    }

    enum PipelineError: Error {
        case undecodable
        case encodingFailed
    }

    /// Re-encode `raw` (HEIC/PNG/JPEG/…) for upload.
    ///
    /// Everything goes through one decode → thumbnail → encode pass, even
    /// images already small enough: the re-encode is what guarantees EXIF/GPS
    /// never leaves the phone (no metadata is copied to the destination), and
    /// the thumbnail's `WithTransform` bakes the EXIF orientation into the
    /// pixels so stripping it can't sideways a photo. Alpha keeps PNG;
    /// everything else becomes JPEG.
    ///
    /// `date`/`suffix` are injectable so tests get deterministic names.
    static func process(_ raw: Data,
                        date: Date = Date(),
                        suffix: String = Self.randomSuffix()) throws -> Processed {
        guard let source = CGImageSourceCreateWithData(raw as CFData, nil) else {
            throw PipelineError.undecodable
        }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixelSize,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            throw PipelineError.undecodable
        }

        // An alpha CHANNEL is not transparency: simulator screenshots and
        // some camera pipelines hand over fully-opaque RGBA, and treating
        // the channel as the signal shipped a 4.6MB PNG where an ~800KB
        // JPEG carried the same pixels. Only images with at least one
        // actually-transparent pixel keep PNG.
        let hasAlpha: Bool
        switch image.alphaInfo {
        case .none, .noneSkipFirst, .noneSkipLast:
            hasAlpha = false
        default:
            hasAlpha = hasTransparentPixels(image)
        }

        let type: UTType = hasAlpha ? .png : .jpeg
        let encoded = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            encoded, type.identifier as CFString, 1, nil) else {
            throw PipelineError.encodingFailed
        }
        // Only the compression quality — deliberately NO metadata dictionary,
        // which is the strip: EXIF, GPS, maker notes all stay on the phone.
        let encodeOptions: [CFString: Any] = hasAlpha
            ? [:]
            : [kCGImageDestinationLossyCompressionQuality: jpegQuality]
        CGImageDestinationAddImage(destination, image, encodeOptions as CFDictionary)
        guard CGImageDestinationFinalize(destination) else {
            throw PipelineError.encodingFailed
        }

        return Processed(
            data: encoded as Data,
            filename: filename(date: date, suffix: suffix, ext: hasAlpha ? "png" : "jpg"),
            pixelWidth: image.width,
            pixelHeight: image.height)
    }

    /// Whether any pixel is actually transparent, decided from the alpha
    /// bytes themselves — the image redrawn into an RGBA context at full
    /// thumbnail resolution (≤2048², a ~16MB pass) so a small transparent
    /// region can't be averaged away by downsampling. Threshold below 250
    /// rather than 255: resampling bleeds a whisker of coverage into edge
    /// pixels of fully-opaque images.
    private static func hasTransparentPixels(_ image: CGImage) -> Bool {
        let width = image.width, height = image.height
        guard width > 0, height > 0,
              let context = CGContext(
                  data: nil, width: width, height: height,
                  bitsPerComponent: 8, bytesPerRow: width * 4,
                  space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return true }   // can't inspect → keep PNG, the lossless err
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let data = context.data else { return true }
        let pixels = data.bindMemory(to: UInt8.self, capacity: width * height * 4)
        var index = 3   // RGBA — alpha is every fourth byte
        let end = width * height * 4
        while index < end {
            if pixels[index] < 250 { return true }
            index += 4
        }
        return false
    }

    /// `IMG-20260815-142033-a3f2.jpg` — sortable, collision-free, and free of
    /// the local photo-library name (which can carry a place or person).
    static func filename(date: Date, suffix: String, ext: String) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return "IMG-\(formatter.string(from: date))-\(suffix).\(ext)"
    }

    /// `VID-20260815-142033-a3f2.mp4` — sortable, collision-free, and free of
    /// the local photo-library name.
    static func videoFilename(date: Date = Date(),
                              suffix: String = Self.randomSuffix(),
                              ext: String = "mp4") -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return "VID-\(formatter.string(from: date))-\(suffix).\(sanitizedVideoExtension(ext))"
    }

    static func sanitizedVideoExtension(_ ext: String) -> String {
        let cleaned = ext.trimmingCharacters(in: CharacterSet(charactersIn: ". ")).lowercased()
        guard (1...8).contains(cleaned.count),
              cleaned.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) else {
            return "mp4"
        }
        return cleaned
    }

    static func videoThumbnail(at url: URL,
                               maxSize: CGSize = CGSize(width: 176, height: 176)) -> UIImage? {
        let asset = AVURLAsset(url: url)
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = maxSize
        var actualTime: CMTime = .zero
        guard let cgImage = try? generator.copyCGImage(at: .zero, actualTime: &actualTime) else {
            return nil
        }
        return UIImage(cgImage: cgImage)
    }

    static func randomSuffix() -> String {
        String(format: "%04x", UInt16.random(in: .min ... .max))
    }

    /// The text pasted at the prompt for uploaded paths — the shared model's
    /// rule (`crates/app/src/image_attachment.rs`): bare, padded with spaces,
    /// quoted only when a path carries a space or a quote; `@path` for the
    /// agents that read only that; aider's `/add`.
    static func insertText(forRemotePaths paths: [String],
                           style: ImageInsertStyle = .barePath) -> String {
        imageInsertText(paths: paths, style: style)
    }
}

// MARK: - Agent-aware insert format

/// How the active pane's agent best receives an image path: the shared
/// model's (`crates/app/src/image_attachment.rs`'s `InsertStyle`) — a bare
/// path for Claude Code, Codex, Goose and shells; `@path` for Gemini CLI and
/// Qwen Code; `/add` for aider.
typealias ImageInsertStyle = ImagePasteStyle

extension ImagePasteStyle {
    /// From the pane's agent signal: the hook-stamped `@moshpit_agent`, else
    /// the pane's foreground command. nil / unrecognized → the default.
    static func forAgent(_ agent: String?) -> ImageInsertStyle {
        imageInsertStyleForAgent(agent: agent)
    }
}

// MARK: - Session upload log

/// Numbered record of every image this session has uploaded, so a picture can
/// be re-referenced (#1, #2, …) and re-inserted without re-uploading — the
/// terminal-side equivalent of Claude Code's `[Image #N]` mental model, which
/// itself can't exist over SSH (its placeholder only triggers on a LOCAL
/// clipboard paste; remote reads go through file paths).
struct ImageUploadLog: Equatable {
    struct Entry: Identifiable, Equatable {
        let id: UUID
        /// 1-based session number — stable once assigned.
        let number: Int
        let remotePath: String
        var filename: String { (remotePath as NSString).lastPathComponent }
    }

    private(set) var entries: [Entry] = []

    @discardableResult
    mutating func record(remotePath: String) -> Entry {
        let entry = Entry(id: UUID(), number: entries.count + 1, remotePath: remotePath)
        entries.append(entry)
        return entry
    }
}

// MARK: - Clipboard reading

/// Raw image bytes off the pasteboard, originals preferred over re-encodes.
enum ClipboardImageReader {
    /// Preference order per item: HEIC and PNG are what screenshots and
    /// camera copies actually carry; TIFF is the lowest-fidelity fallback
    /// UIKit synthesizes.
    static let preferredTypes = [UTType.heic, UTType.png, UTType.jpeg, UTType.tiff]
        .map(\.identifier)

    /// One Data per clipboard item that carries an image. Synchronous
    /// pasteboard reads can block for over a second (cross-app paste prompt +
    /// pasteboardd round trip) — call OFF the main thread.
    static func read(from pasteboard: UIPasteboard = .general) -> [Data] {
        var out: [Data] = []
        for index in 0..<pasteboard.numberOfItems {
            let item = IndexSet(integer: index)
            for type in preferredTypes {
                if let data = pasteboard.data(forPasteboardType: type, inItemSet: item)?.first {
                    out.append(data)
                    break
                }
            }
        }
        return out
    }
}

enum PickedAttachment: Sendable {
    case imageData(Data)
    case videoFile(URL, ext: String)
}

struct VideoAttachmentTransferable: Transferable {
    let url: URL
    let ext: String

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { received in
            let ext = ImageAttachmentPipeline.sanitizedVideoExtension(received.file.pathExtension)
            let copyURL = FileManager.default.temporaryDirectory
                .appendingPathComponent("moshpit-picked-\(UUID().uuidString).\(ext)")
            if FileManager.default.fileExists(atPath: copyURL.path) {
                try? FileManager.default.removeItem(at: copyURL)
            }
            try FileManager.default.copyItem(at: received.file, to: copyURL)
            return Self(url: copyURL, ext: ext)
        }
    }
}

// MARK: - Upload transport seam

/// What the attachment flow needs from a transport: one call that lands bytes
/// in the app's remote uploads directory and returns the absolute path.
/// The Rust session's lent connection provides it (``BorrowedHost``); tests
/// provide a fake.
protocol FileUploader: Sendable {
    func uploadToUploadsDirectory(
        _ data: Data,
        named filename: String,
        progress: (@Sendable (Double) -> Void)?) async throws -> String

    func uploadFileToUploadsDirectory(
        _ localURL: URL,
        named filename: String,
        progress: (@Sendable (Double) -> Void)?) async throws -> String
}

extension FileUploader {
    func uploadFileToUploadsDirectory(
        _ localURL: URL,
        named filename: String,
        progress: (@Sendable (Double) -> Void)?) async throws -> String {
        let data = try Data(contentsOf: localURL)
        return try await uploadToUploadsDirectory(data, named: filename, progress: progress)
    }
}

// MARK: - Controller

/// Owns one picker-to-paste attachment flow: process the picked images,
/// upload them over the session's SSH channel, and hand back the paste text.
/// Mirrors `VoiceDictationController`'s compose-then-commit shape — nothing
/// reaches the PTY until the user says Insert or Send.
///
/// The flow's rules are the shared model's (`crates/app/src/image_attachment.rs`,
/// ``ImageAttachmentsHandle``): one upload at a time, progress weighted by
/// bytes and never going back, a retry uploading only what has not landed,
/// no paste until every file landed. This class does the platform's part —
/// ImageIO, the thumbnails, the uploads — and mirrors the phase.
@MainActor
@Observable
final class ImageAttachmentController {

    enum Phase: Equatable {
        case processing
        /// Overall fraction across every file (bytes-weighted).
        case uploading(Double)
        /// Everything landed; `insertText()` is ready.
        case ready
        case failed(String)
    }

    struct Attachment: Identifiable {
        let id = UUID()
        var thumbnail: UIImage?
        var byteCount = 0
        var remotePath: String?
        /// 1-based number in the session's upload log, assigned at `.ready`.
        var sessionNumber: Int?
    }

    private(set) var phase: Phase = .processing
    private(set) var attachments: [Attachment] = []

    /// Called once when every upload has landed, with the remote paths in
    /// attachment order; returns the session numbers the host assigned
    /// (empty to skip numbering). Lets the session's upload log own the
    /// counter while the overlay still shows #N on each thumbnail.
    @ObservationIgnored var onReady: (([String]) -> [Int])?

    /// Resolves the transport when the flow actually needs it — async
    /// because a pure-mosh session dials an SSH connection on demand (the
    /// session has none to reuse). A throw here lands in `.failed` with the
    /// transport's own user-facing message.
    private enum PreparedPayload {
        case data(Data)
        case file(URL)
    }

    private struct PreparedItem {
        let filename: String
        let byteCount: Int
        let payload: PreparedPayload
    }

    @ObservationIgnored private let uploaderProvider: () async throws -> any FileUploader
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private let flow = ImageAttachmentsHandle()
    /// Processed items held for retry — a failed upload shouldn't re-run
    /// the pipeline, and the model never re-uploads the files that landed.
    @ObservationIgnored private var prepared: [PreparedItem] = []
    @ObservationIgnored private var tempFileURLs: [URL] = []

    init(uploaderProvider: @escaping () async throws -> any FileUploader) {
        self.uploaderProvider = uploaderProvider
    }

    deinit {
        for url in tempFileURLs {
            try? FileManager.default.removeItem(at: url)
        }
    }

    private func cleanupTempFiles() {
        for url in tempFileURLs {
            try? FileManager.default.removeItem(at: url)
        }
        tempFileURLs.removeAll()
    }

    /// Kick off processing + upload for the picked images. UI state flows
    /// through `phase`; the caller only comes back for `insertText()`.
    func start(pickedData: [Data]) {
        start(picked: pickedData.map { .imageData($0) })
    }

    /// Kick off processing + upload for picked images and/or video files.
    func start(picked: [PickedAttachment]) {
        work = Task { [weak self] in
            await self?.run(picked: picked)
        }
    }

    /// Re-attempt after `.failed`: transport re-acquired (the failure may
    /// have BEEN the transport), pipeline skipped, already-landed files kept.
    func retry() {
        guard flow.retry() else { return }
        sync()
        work = Task { [weak self] in
            await self?.upload()
        }
    }

    func cancel() {
        work?.cancel()
        cleanupTempFiles()
    }

    /// The paste payload — nil until every upload landed. `style` follows
    /// the active pane's agent (see `ImageInsertStyle`).
    func insertText(style: ImageInsertStyle = .barePath) -> String? {
        flow.insertText(style: style)
    }

    /// The model's phase and where each file landed, mirrored.
    private func sync() {
        let now: Phase = switch flow.phase() {
        case .processing: .processing
        case .uploading(let fraction): .uploading(fraction)
        case .ready: .ready
        case .failed(let why): .failed(why)
        }
        if now != phase { phase = now }
        let paths = flow.remotePaths()
        let numbers = flow.numbers()
        for index in attachments.indices where index < paths.count {
            if attachments[index].remotePath != paths[index] { attachments[index].remotePath = paths[index] }
            let number = index < numbers.count ? numbers[index].map { Int($0) } : nil
            if attachments[index].sessionNumber != number { attachments[index].sessionNumber = number }
        }
    }

    private func run(picked: [PickedAttachment]) async {
        for case .videoFile(let url, _) in picked {
            tempFileURLs.append(url)
        }
        do {
            // Process off the main actor — ImageIO decode of a 48MP photo or
            // AVFoundation first-frame extraction is real work — then upload one
            // at a time (the model's rule).
            var items: [(PreparedItem, UIImage?)] = []
            for entry in picked {
                try Task.checkCancellation()
                let preparedEntry: (PreparedItem, UIImage?) = try await Task.detached(priority: .userInitiated) {
                    switch entry {
                    case .imageData(let raw):
                        let processed = try ImageAttachmentPipeline.process(raw)
                        let thumb = UIImage(data: processed.data)?
                            .preparingThumbnail(of: CGSize(width: 88, height: 88))
                        return (
                            PreparedItem(filename: processed.filename,
                                         byteCount: processed.data.count,
                                         payload: .data(processed.data)),
                            thumb
                        )
                    case .videoFile(let url, let ext):
                        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize)
                            ?? ((try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int) ?? 0)
                        let thumb = ImageAttachmentPipeline.videoThumbnail(at: url)
                        return (
                            PreparedItem(filename: ImageAttachmentPipeline.videoFilename(ext: ext),
                                         byteCount: size,
                                         payload: .file(url)),
                            thumb
                        )
                    }
                }.value
                items.append(preparedEntry)
            }
            prepared = items.map(\.0)
            attachments = items.map { item, thumb in
                Attachment(thumbnail: thumb, byteCount: item.byteCount)
            }
            flow.processed(sizes: prepared.map { UInt64($0.byteCount) })
            sync()
        } catch is CancellationError {
            cleanupTempFiles()
            return  // the overlay is already gone; nothing to show
        } catch {
            flow.failed(why: error.localizedDescription)
            sync()
            return
        }
        await upload()
    }

    /// The upload leg, shared by the first run and every retry: the model
    /// names the next file that has not landed.
    private func upload() async {
        do {
            let uploader = try await uploaderProvider()
            while let next = flow.next() {
                sync()
                try Task.checkCancellation()
                let index = Int(next)
                guard index < prepared.count else { break }
                let item = prepared[index]
                let reportProgress: @Sendable (Double) -> Void = { [weak self] fraction in
                    Task { @MainActor [weak self] in
                        // The model never goes back past a later report.
                        _ = self?.flow.progress(index: next, fraction: fraction)
                        self?.sync()
                    }
                }
                let path: String
                switch item.payload {
                case .data(let data):
                    path = try await uploader.uploadToUploadsDirectory(
                        data, named: item.filename, progress: reportProgress)
                case .file(let url):
                    path = try await uploader.uploadFileToUploadsDirectory(
                        url, named: item.filename, progress: reportProgress)
                }
                if flow.landed(index: next, path: path) {
                    let paths = flow.remotePaths().compactMap { $0 }
                    if let numbers = onReady?(paths) {
                        flow.numbered(numbers: numbers.map { UInt64(max(0, $0)) })
                    }
                }
                sync()
            }
            sync()
            if case .ready = phase {
                cleanupTempFiles()
            }
        } catch is CancellationError {
            cleanupTempFiles()
            // The overlay is already gone; nothing to show.
        } catch {
            flow.failed(why: error.localizedDescription)
            sync()
        }
    }
}
