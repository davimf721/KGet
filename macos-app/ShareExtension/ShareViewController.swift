//
//  ShareViewController.swift
//  KGet Share Extension
//
//  Handles "Share > KGet" from Safari, Finder, and any macOS app.
//  Encodes the shared URL into a kget:// custom-scheme URL and
//  opens the main KGet app via NSWorkspace.
//

import Cocoa
import UniformTypeIdentifiers
import os

class ShareViewController: NSViewController {

    override var nibName: NSNib.Name? { nil }

    override func loadView() {
        self.view = NSView(frame: NSRect(x: 0, y: 0, width: 0, height: 0))
        processSharedItems()
    }

    // MARK: - Item Processing

    private static let log = Logger(subsystem: "com.davimf721.kget.ShareExtension", category: "share")

    private func processSharedItems() {
        let attachments = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
            .flatMap { $0.attachments ?? [] }
        // A web page usually comes as a URL plus its title as text: prefer the
        // URL, whichever attachment carries it.
        if let provider = attachments.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.url.identifier) }) {
            loadURL(from: provider)
        } else if let provider = attachments.first(where: {
            $0.hasItemConformingToTypeIdentifier(UTType.plainText.identifier)
        }) {
            provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { [weak self] item, error in
                self?.open(SharedLink.string(from: item), source: "text", error: error)
            }
        } else {
            Self.log.error("Nothing to share: \(attachments.count) attachment(s), none with a URL or text")
            complete()
        }
    }

    /// `loadObject(ofClass: NSURL.self)` decodes the URL whatever form the
    /// sharing app used; `loadItem` is the fallback (KGE-114).
    private func loadURL(from provider: NSItemProvider) {
        guard provider.canLoadObject(ofClass: NSURL.self) else {
            provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { [weak self] item, error in
                self?.open(SharedLink.string(from: item), source: "url item", error: error)
            }
            return
        }
        _ = provider.loadObject(ofClass: NSURL.self) { [weak self] object, error in
            if let link = SharedLink.string(from: object) {
                self?.open(link, source: "url", error: nil)
                return
            }
            provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, itemError in
                self?.open(SharedLink.string(from: item), source: "url item", error: itemError ?? error)
            }
        }
    }

    // MARK: - Open KGet

    /// Opens `kget://download?url=<link>`, which activates the main app with
    /// the link in its New Download sheet.
    private func open(_ link: String?, source: String, error: Error?) {
        guard let link else {
            let reason = error.map { String(describing: $0) } ?? "unreadable item"
            Self.log.error("Shared \(source, privacy: .public) gave no link: \(reason, privacy: .public)")
            complete()
            return
        }
        guard SharedLink.looksLikeDownloadURL(link), let kgetURL = SharedLink.kgetURL(for: link) else {
            Self.log.error("Shared \(source, privacy: .public) is not a download link: \(link, privacy: .private)")
            complete()
            return
        }
        DispatchQueue.main.async {
            if !NSWorkspace.shared.open(kgetURL) {
                Self.log.error("Could not open KGet for the shared link")
            }
            self.complete()
        }
    }

    /// Ends the request on the main queue, whichever queue the item provider
    /// called back on.
    private func complete() {
        guard Thread.isMainThread else {
            DispatchQueue.main.async { self.complete() }
            return
        }
        extensionContext?.completeRequest(returningItems: [], completionHandler: nil)
    }

    // MARK: - IBActions (called by the system if a nib were present)

    @IBAction func send(_ sender: AnyObject?) {
        extensionContext?.completeRequest(returningItems: [], completionHandler: nil)
    }

    @IBAction func cancel(_ sender: AnyObject?) {
        let err = NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError)
        extensionContext?.cancelRequest(withError: err)
    }
}
