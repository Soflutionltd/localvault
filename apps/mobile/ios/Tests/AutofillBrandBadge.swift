import UIKit

// Compile with AutofillSharedStore and AutofillBrandCatalog for the iOS simulator.
@main
struct AutofillBrandBadgeTest {
    static func main() throws {
        let cases = [("Personal", "github.com"), ("Work", "https://gist.github.com/"), ("GitHub", "")]
        let badge = AutofillBrandCatalog.badgeImage(title: "", domain: "github.com")
        precondition(badge.size == CGSize(width: 38, height: 38))
        guard let png = badge.pngData() else { preconditionFailure("Missing GitHub badge") }
        for (title, domain) in cases {
            guard case .github? = AutofillBrandCatalog.detectBrand(title: title, domain: domain)?.style else {
                preconditionFailure("Expected the GitHub artwork instead of a generic symbol")
            }
            precondition(AutofillBrandCatalog.badgeImage(title: title, domain: domain).pngData() == png)
        }
        precondition(AutofillBrandCatalog.detectBrand(title: "", domain: "notgithub.com") == nil)
        precondition(AutofillBrandCatalog.detectBrand(title: "", domain: "github.com.example.org") == nil)
        if let output = CommandLine.arguments.dropFirst().first {
            try png.write(to: URL(fileURLWithPath: output))
        }
        print("GitHub AutoFill badge checks passed")
    }
}
