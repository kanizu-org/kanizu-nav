import SwiftUI
import UIKit

struct ShareTraceItem: Identifiable, Equatable {
    let id = UUID()
    let url: URL
}

/// Native iOS Share Sheet wrapper (`UIActivityViewController`) for exporting local JSONL field traces.
struct ShareSheetView: UIViewControllerRepresentable {
    let activityItems: [Any]

    func makeUIViewController(context: Context) -> UIActivityViewController {
        let controller = UIActivityViewController(activityItems: activityItems, applicationActivities: nil)
        if let popover = controller.popoverPresentationController {
            popover.permittedArrowDirections = []
        }
        return controller
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
