import UIKit

// MARK: - Search & A-Z Ranking (aligned with Mac Desktop & Mobile Flutter)

enum AutofillSearch {
    static func normalize(_ raw: String) -> String {
        raw.folding(options: [.diacriticInsensitive, .caseInsensitive], locale: Locale(identifier: "fr_FR"))
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
    }

    static func stripUrlPrefix(_ raw: String) -> String {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if let range = s.range(of: "://") {
            s = String(s[range.upperBound...])
        }
        if s.lowercased().hasPrefix("www.") {
            s = String(s.dropFirst(4))
        }
        return s
    }

    static func extractHost(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        let candidate = trimmed.contains("://") ? trimmed : "https://\(trimmed)"
        if let host = URL(string: candidate)?.host?.lowercased(), !host.isEmpty {
            return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        }
        var fallback = stripUrlPrefix(trimmed).lowercased()
        if let slash = fallback.firstIndex(of: "/") { fallback = String(fallback[..<slash]) }
        if let colon = fallback.firstIndex(of: ":") { fallback = String(fallback[..<colon]) }
        return fallback
    }

    static func alphaTitleKey(_ title: String) -> String {
        let cleaned = stripUrlPrefix(normalize(title))
        if let dot = cleaned.firstIndex(of: ".") {
            let suffix = String(cleaned[dot...])
            if [".com", ".fr", ".net", ".org", ".io", ".co", ".app", ".dev", ".eu", ".ai", ".tv", ".uk", ".de", ".es", ".it"].contains(suffix) {
                return String(cleaned[..<dot])
            }
        }
        return cleaned
    }

    static func compareAlphabetically(_ a: AutofillEntry, _ b: AutofillEntry) -> Bool {
        let ka = alphaTitleKey(a.title)
        let kb = alphaTitleKey(b.title)
        if ka != kb { return ka < kb }
        let ua = normalize(a.username)
        let ub = normalize(b.username)
        if ua != ub { return ua < ub }
        return normalize(a.title) < normalize(b.title)
    }

    static func compareSuggestions(
        _ a: AutofillEntry,
        _ b: AutofillEntry,
        usage: [String: AutofillUsageStat]
    ) -> Bool {
        let statA = usage[a.id]
        let statB = usage[b.id]
        let usedA = statA?.lastUsedMs ?? 0
        let usedB = statB?.lastUsedMs ?? 0
        if usedA != usedB { return usedA > usedB }
        let countA = statA?.useCount ?? 0
        let countB = statB?.useCount ?? 0
        if countA != countB { return countA > countB }
        if a.isFavorite != b.isFavorite { return a.isFavorite }
        if a.updatedAtMs != b.updatedAtMs { return a.updatedAtMs > b.updatedAtMs }
        let ua = normalize(a.username)
        let ub = normalize(b.username)
        if ua != ub { return ua < ub }
        return compareAlphabetically(a, b)
    }

    static func score(_ entry: AutofillEntry, query: String) -> Int {
        let normalized = normalize(query)
        guard !normalized.isEmpty else { return 0 }
        let tokens = normalized.split(whereSeparator: \.isWhitespace).map(String.init)
        guard !tokens.isEmpty else { return 0 }

        let title = normalize(entry.title)
        let titleClean = stripUrlPrefix(title)
        let user = normalize(entry.username)
        let domain = extractHost(entry.domain)

        var total = 0
        for token in tokens {
            var best = 0
            if title == token || titleClean == token {
                best = max(best, 1000)
            } else if title.hasPrefix(token) || titleClean.hasPrefix(token) {
                best = max(best, 880)
            } else if titleClean.range(of: "(^|[\\s._/-])" + NSRegularExpression.escapedPattern(for: token), options: .regularExpression) != nil {
                best = max(best, 760)
            } else if title.contains(token) {
                best = max(best, 640)
            }

            if !domain.isEmpty {
                let firstLabel = domain.split(separator: ".").first.map(String.init) ?? ""
                if domain == token || firstLabel == token {
                    best = max(best, 920)
                } else if domain.hasPrefix(token) || firstLabel.hasPrefix(token) {
                    best = max(best, 820)
                } else if domain.contains(token) {
                    best = max(best, 560)
                }
            }

            if !user.isEmpty {
                if user == token {
                    best = max(best, 700)
                } else if user.hasPrefix(token) {
                    best = max(best, 600)
                } else if user.contains(token) {
                    best = max(best, 440)
                }
            }

            if best == 0 { return 0 }
            total += best
        }

        if entry.isFavorite { total += 20 }
        return total
    }

    static func rank(
        _ entries: [AutofillEntry],
        query: String,
        usage: [String: AutofillUsageStat] = [:]
    ) -> [AutofillEntry] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty {
            return entries.sorted(by: compareAlphabetically)
        }
        return entries
            .compactMap { entry -> (AutofillEntry, Int)? in
                let s = score(entry, query: trimmed)
                return s > 0 ? (entry, s) : nil
            }
            .sorted { lhs, rhs in
                if lhs.1 != rhs.1 { return lhs.1 > rhs.1 }
                let statL = usage[lhs.0.id]
                let statR = usage[rhs.0.id]
                let usedL = statL?.lastUsedMs ?? 0
                let usedR = statR?.lastUsedMs ?? 0
                if usedL != usedR { return usedL > usedR }
                let countL = statL?.useCount ?? 0
                let countR = statR?.useCount ?? 0
                if countL != countR { return countL > countR }
                return compareAlphabetically(lhs.0, rhs.0)
            }
            .map(\.0)
    }
}

// MARK: - Offline Brand Badge Catalog (Retina CoreGraphics + Pastel Monograms)

enum AutofillBrandCatalog {
    struct BrandSpec {
        let id: String
        let name: String
        let domains: [String]
        let keywords: [String]
        let bgHex: UInt32
        let fgHex: UInt32
        let style: Style

        enum Style {
            case instagram
            case google
            case microsoft
            case apple
            case github
            case slack
            case figma
            case youtube
            case spotify
            case vercel
            case supabase
            case cloudflare
            case amazon
            case text(String, fontSize: CGFloat, weight: UIFont.Weight, serif: Bool)
            case symbol(String)
        }
    }

    private static let cache = NSCache<NSString, UIImage>()

    private static let pastelPalettes: [(UInt32, UInt32)] = [
        (0xF0E6D8, 0x6F4A23),
        (0xDDECE7, 0x1F5D4E),
        (0xE6E4F5, 0x3E3682),
        (0xF4E2D8, 0x7A3B20),
        (0xDCEAF7, 0x1D4E89),
        (0xF3DFE8, 0x7E2B53),
        (0xE3EDE1, 0x365B32),
        (0xEAE5DF, 0x4D463F),
    ]

    private static let brands: [BrandSpec] = [
        BrandSpec(id: "instagram", name: "Instagram", domains: ["instagram.com", "instagr.am"], keywords: ["instagram", "insta"], bgHex: 0xD62976, fgHex: 0xFFFFFF, style: .instagram),
        BrandSpec(id: "google", name: "Google", domains: ["google.com", "google.fr", "gmail.com", "accounts.google.com", "mail.google.com", "drive.google.com", "workspace.google.com"], keywords: ["google", "gmail"], bgHex: 0xFFFFFF, fgHex: 0x4285F4, style: .google),
        BrandSpec(id: "apple", name: "Apple", domains: ["apple.com", "icloud.com", "appleid.apple.com", "appstoreconnect.apple.com", "developer.apple.com"], keywords: ["apple", "icloud"], bgHex: 0x111111, fgHex: 0xFFFFFF, style: .apple),
        BrandSpec(id: "microsoft", name: "Microsoft", domains: ["microsoft.com", "live.com", "outlook.com", "hotmail.com", "office.com", "microsoftonline.com", "azure.com"], keywords: ["microsoft", "outlook", "hotmail", "office365", "azure"], bgHex: 0xF5F5F7, fgHex: 0x111111, style: .microsoft),
        BrandSpec(id: "facebook", name: "Facebook", domains: ["facebook.com", "fb.com", "messenger.com", "meta.com", "business.facebook.com"], keywords: ["facebook", "meta", "messenger"], bgHex: 0x1877F2, fgHex: 0xFFFFFF, style: .text("f", fontSize: 24, weight: .black, serif: false)),
        BrandSpec(id: "x", name: "X", domains: ["x.com", "twitter.com"], keywords: ["twitter"], bgHex: 0x0F1419, fgHex: 0xFFFFFF, style: .text("𝕏", fontSize: 20, weight: .bold, serif: false)),
        BrandSpec(id: "linkedin", name: "LinkedIn", domains: ["linkedin.com"], keywords: ["linkedin"], bgHex: 0x0A66C2, fgHex: 0xFFFFFF, style: .text("in", fontSize: 18, weight: .black, serif: false)),
        BrandSpec(id: "youtube", name: "YouTube", domains: ["youtube.com", "youtu.be"], keywords: ["youtube"], bgHex: 0xFF0000, fgHex: 0xFFFFFF, style: .youtube),
        BrandSpec(id: "tiktok", name: "TikTok", domains: ["tiktok.com", "ads.tiktok.com"], keywords: ["tiktok"], bgHex: 0x111111, fgHex: 0xFFFFFF, style: .symbol("music.note")),
        BrandSpec(id: "whatsapp", name: "WhatsApp", domains: ["whatsapp.com", "web.whatsapp.com"], keywords: ["whatsapp"], bgHex: 0x25D366, fgHex: 0xFFFFFF, style: .symbol("phone.fill")),
        BrandSpec(id: "github", name: "GitHub", domains: ["github.com", "gist.github.com"], keywords: ["github"], bgHex: 0x161B22, fgHex: 0xFFFFFF, style: .github),
        BrandSpec(id: "gitlab", name: "GitLab", domains: ["gitlab.com"], keywords: ["gitlab"], bgHex: 0xFC6D26, fgHex: 0xFFFFFF, style: .text("GL", fontSize: 15, weight: .black, serif: false)),
        BrandSpec(id: "cloudflare", name: "Cloudflare", domains: ["cloudflare.com", "dash.cloudflare.com"], keywords: ["cloudflare"], bgHex: 0xF38020, fgHex: 0xFFFFFF, style: .cloudflare),
        BrandSpec(id: "stripe", name: "Stripe", domains: ["stripe.com", "dashboard.stripe.com"], keywords: ["stripe"], bgHex: 0x635BFF, fgHex: 0xFFFFFF, style: .text("S", fontSize: 22, weight: .black, serif: false)),
        BrandSpec(id: "amazon", name: "Amazon", domains: ["amazon.com", "amazon.fr", "amazon.co.uk", "amazon.de", "amazon.es", "amazon.it", "aws.amazon.com"], keywords: ["amazon", "aws"], bgHex: 0x232F3E, fgHex: 0xFFFFFF, style: .amazon),
        BrandSpec(id: "netflix", name: "Netflix", domains: ["netflix.com"], keywords: ["netflix"], bgHex: 0x141414, fgHex: 0xE50914, style: .text("N", fontSize: 23, weight: .black, serif: false)),
        BrandSpec(id: "spotify", name: "Spotify", domains: ["spotify.com"], keywords: ["spotify"], bgHex: 0x1DB954, fgHex: 0xFFFFFF, style: .spotify),
        BrandSpec(id: "paypal", name: "PayPal", domains: ["paypal.com", "paypal.fr"], keywords: ["paypal"], bgHex: 0x003087, fgHex: 0xFFFFFF, style: .text("P", fontSize: 22, weight: .black, serif: false)),
        BrandSpec(id: "discord", name: "Discord", domains: ["discord.com", "discordapp.com"], keywords: ["discord"], bgHex: 0x5865F2, fgHex: 0xFFFFFF, style: .symbol("gamecontroller.fill")),
        BrandSpec(id: "slack", name: "Slack", domains: ["slack.com"], keywords: ["slack"], bgHex: 0x4A154B, fgHex: 0xFFFFFF, style: .slack),
        BrandSpec(id: "notion", name: "Notion", domains: ["notion.so", "notion.site"], keywords: ["notion"], bgHex: 0xFFFFFF, fgHex: 0x111111, style: .text("N", fontSize: 21, weight: .bold, serif: true)),
        BrandSpec(id: "figma", name: "Figma", domains: ["figma.com"], keywords: ["figma"], bgHex: 0x1E1E1E, fgHex: 0xFFFFFF, style: .figma),
        BrandSpec(id: "linear", name: "Linear", domains: ["linear.app"], keywords: ["linear"], bgHex: 0x5E6AD2, fgHex: 0xFFFFFF, style: .text("L", fontSize: 20, weight: .bold, serif: false)),
        BrandSpec(id: "vercel", name: "Vercel", domains: ["vercel.com"], keywords: ["vercel"], bgHex: 0x000000, fgHex: 0xFFFFFF, style: .vercel),
        BrandSpec(id: "supabase", name: "Supabase", domains: ["supabase.com", "supabase.co"], keywords: ["supabase"], bgHex: 0x1C1C1C, fgHex: 0x3ECF8E, style: .supabase),
        BrandSpec(id: "openai", name: "OpenAI", domains: ["openai.com", "chatgpt.com"], keywords: ["openai", "chatgpt"], bgHex: 0x10A37F, fgHex: 0xFFFFFF, style: .symbol("sparkles")),
        BrandSpec(id: "anthropic", name: "Claude", domains: ["anthropic.com", "claude.ai", "console.anthropic.com"], keywords: ["anthropic", "claude"], bgHex: 0xD97757, fgHex: 0xFFFFFF, style: .symbol("sparkle")),
        BrandSpec(id: "dropbox", name: "Dropbox", domains: ["dropbox.com"], keywords: ["dropbox"], bgHex: 0x0061FF, fgHex: 0xFFFFFF, style: .symbol("shippingbox.fill")),
        BrandSpec(id: "airbnb", name: "Airbnb", domains: ["airbnb.com", "airbnb.fr"], keywords: ["airbnb"], bgHex: 0xFF5A5F, fgHex: 0xFFFFFF, style: .symbol("house.fill")),
        BrandSpec(id: "booking", name: "Booking.com", domains: ["booking.com"], keywords: ["booking"], bgHex: 0x003580, fgHex: 0xFFFFFF, style: .text("B.", fontSize: 19, weight: .black, serif: false)),
        BrandSpec(id: "revolut", name: "Revolut", domains: ["revolut.com"], keywords: ["revolut"], bgHex: 0x191C1F, fgHex: 0xFFFFFF, style: .text("R", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "resend", name: "Resend", domains: ["resend.com"], keywords: ["resend"], bgHex: 0x111111, fgHex: 0xFFFFFF, style: .text("R", fontSize: 20, weight: .bold, serif: false)),
        BrandSpec(id: "yahoo", name: "Yahoo", domains: ["yahoo.com", "yahoo.fr", "mail.yahoo.com"], keywords: ["yahoo"], bgHex: 0x6001D2, fgHex: 0xFFFFFF, style: .text("y!", fontSize: 19, weight: .black, serif: false)),
        BrandSpec(id: "reddit", name: "Reddit", domains: ["reddit.com"], keywords: ["reddit"], bgHex: 0xFF4500, fgHex: 0xFFFFFF, style: .text("r/", fontSize: 18, weight: .black, serif: false)),
        BrandSpec(id: "twitch", name: "Twitch", domains: ["twitch.tv"], keywords: ["twitch"], bgHex: 0x9146FF, fgHex: 0xFFFFFF, style: .symbol("play.tv.fill")),
        BrandSpec(id: "pinterest", name: "Pinterest", domains: ["pinterest.com", "pinterest.fr"], keywords: ["pinterest"], bgHex: 0xE60023, fgHex: 0xFFFFFF, style: .text("P", fontSize: 21, weight: .black, serif: true)),
        BrandSpec(id: "snapchat", name: "Snapchat", domains: ["snapchat.com"], keywords: ["snapchat"], bgHex: 0xFFFC00, fgHex: 0x111111, style: .symbol("camera.fill")),
        BrandSpec(id: "telegram", name: "Telegram", domains: ["telegram.org", "t.me", "web.telegram.org"], keywords: ["telegram"], bgHex: 0x26A5E4, fgHex: 0xFFFFFF, style: .symbol("paperplane.fill")),
        BrandSpec(id: "zoom", name: "Zoom", domains: ["zoom.us"], keywords: ["zoom"], bgHex: 0x2D8CFF, fgHex: 0xFFFFFF, style: .symbol("video.fill")),
        BrandSpec(id: "shopify", name: "Shopify", domains: ["shopify.com", "myshopify.com"], keywords: ["shopify"], bgHex: 0x95BF47, fgHex: 0xFFFFFF, style: .symbol("bag.fill")),
        BrandSpec(id: "ovh", name: "OVHcloud", domains: ["ovh.com", "ovhcloud.com", "ovh.net"], keywords: ["ovh", "ovhcloud"], bgHex: 0x000E9C, fgHex: 0xFFFFFF, style: .text("OVH", fontSize: 11.5, weight: .black, serif: false)),
        BrandSpec(id: "scaleway", name: "Scaleway", domains: ["scaleway.com", "online.net"], keywords: ["scaleway"], bgHex: 0x4F0599, fgHex: 0xFFFFFF, style: .text("SW", fontSize: 14, weight: .black, serif: false)),
        BrandSpec(id: "hetzner", name: "Hetzner", domains: ["hetzner.com", "hetzner.de"], keywords: ["hetzner"], bgHex: 0xD50C2D, fgHex: 0xFFFFFF, style: .text("H", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "proton", name: "Proton", domains: ["proton.me", "protonmail.com"], keywords: ["proton", "protonmail"], bgHex: 0x6D4AFF, fgHex: 0xFFFFFF, style: .text("P", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "uber", name: "Uber", domains: ["uber.com", "ubereats.com"], keywords: ["uber"], bgHex: 0x111111, fgHex: 0xFFFFFF, style: .text("Uber", fontSize: 11.5, weight: .bold, serif: false)),
        BrandSpec(id: "doctolib", name: "Doctolib", domains: ["doctolib.fr", "doctolib.de", "doctolib.it"], keywords: ["doctolib"], bgHex: 0x107ACA, fgHex: 0xFFFFFF, style: .text("D", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "ameli", name: "Ameli", domains: ["ameli.fr"], keywords: ["ameli"], bgHex: 0x0055A4, fgHex: 0xFFFFFF, style: .symbol("cross.case.fill")),
        BrandSpec(id: "impots", name: "Impots.gouv", domains: ["impots.gouv.fr", "gouv.fr"], keywords: ["impots", "dgfip"], bgHex: 0x000091, fgHex: 0xFFFFFF, style: .symbol("building.columns.fill")),
        BrandSpec(id: "qonto", name: "Qonto", domains: ["qonto.com", "qonto.eu"], keywords: ["qonto"], bgHex: 0x1D1D1F, fgHex: 0xFFFFFF, style: .text("Q", fontSize: 21, weight: .bold, serif: false)),
        BrandSpec(id: "pennylane", name: "Pennylane", domains: ["pennylane.com", "pennylane.tech"], keywords: ["pennylane"], bgHex: 0x0B4F4A, fgHex: 0xFFFFFF, style: .text("P", fontSize: 21, weight: .bold, serif: false)),
        BrandSpec(id: "wise", name: "Wise", domains: ["wise.com", "transferwise.com"], keywords: ["wise", "transferwise"], bgHex: 0x9FE870, fgHex: 0x163300, style: .text("W", fontSize: 20, weight: .black, serif: false)),
        BrandSpec(id: "boursobank", name: "BoursoBank", domains: ["boursobank.com", "boursorama.com"], keywords: ["boursobank", "boursorama"], bgHex: 0x002B5C, fgHex: 0xFFFFFF, style: .text("B", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "orange", name: "Orange", domains: ["orange.fr", "sosh.fr"], keywords: ["orange", "sosh"], bgHex: 0xFF7900, fgHex: 0xFFFFFF, style: .text("O", fontSize: 21, weight: .black, serif: false)),
        BrandSpec(id: "free", name: "Free", domains: ["free.fr", "mobile.free.fr"], keywords: ["freebox"], bgHex: 0xCC0000, fgHex: 0xFFFFFF, style: .text("free", fontSize: 12, weight: .black, serif: false)),
    ]

    static func detectBrand(title: String, domain: String) -> BrandSpec? {
        let host = AutofillSearch.extractHost(domain)
        if !host.isEmpty {
            for brand in brands {
                if brand.domains.contains(where: { host == $0 || host.hasSuffix(".\($0)") }) {
                    return brand
                }
            }
        }
        let normTitle = AutofillSearch.normalize(title)
        if !normTitle.isEmpty {
            for brand in brands {
                for kw in brand.keywords {
                    let pattern = "(^|[^a-z0-9])\(NSRegularExpression.escapedPattern(for: kw))($|[^a-z0-9])"
                    if normTitle.range(of: pattern, options: .regularExpression) != nil {
                        return brand
                    }
                }
                for d in brand.domains {
                    let pattern = "(^|[^a-z0-9-])\(NSRegularExpression.escapedPattern(for: d))($|[^a-z0-9])"
                    if normTitle.range(of: pattern, options: .regularExpression) != nil {
                        return brand
                    }
                }
            }
        }
        return nil
    }

    static func badgeImage(title: String, domain: String, size: CGFloat = 38) -> UIImage {
        let brand = detectBrand(title: title, domain: domain)
        let cacheKey: String
        if let brand {
            cacheKey = "brand:\(brand.id):\(Int(size))"
        } else {
            let initials = monogramLetters(title: title, domain: domain)
            let seed = AutofillSearch.extractHost(domain).isEmpty ? title.lowercased() : AutofillSearch.extractHost(domain)
            let paletteIndex = Int(fnv1a(seed) % UInt32(pastelPalettes.count))
            cacheKey = "mono:\(paletteIndex):\(initials):\(Int(size))"
        }

        if let cached = cache.object(forKey: cacheKey as NSString) {
            return cached
        }

        let image = renderBadge(brand: brand, title: title, domain: domain, size: size)
        cache.setObject(image, forKey: cacheKey as NSString)
        return image
    }

    private static func renderBadge(brand: BrandSpec?, title: String, domain: String, size: CGFloat) -> UIImage {
        let format = UIGraphicsImageRendererFormat()
        format.scale = UIScreen.main.scale
        format.opaque = false
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: size, height: size), format: format)
        let rect = CGRect(x: 0, y: 0, width: size, height: size)
        let radius = size * 0.27

        return renderer.image { ctx in
            let cg = ctx.cgContext
            let clipPath = UIBezierPath(roundedRect: rect, cornerRadius: radius)
            clipPath.addClip()

            guard let brand else {
                // Warm pastel monogram matching Mac & Flutter app
                let seed = AutofillSearch.extractHost(domain).isEmpty ? title.lowercased() : AutofillSearch.extractHost(domain)
                let (bgHex, fgHex) = pastelPalettes[Int(fnv1a(seed) % UInt32(pastelPalettes.count))]
                color(bgHex).setFill()
                cg.fill(rect)
                let initials = monogramLetters(title: title, domain: domain)
                drawCenteredText(
                    initials,
                    in: rect,
                    color: color(fgHex),
                    font: .systemFont(ofSize: size * 0.39, weight: .bold)
                )
                return
            }

            switch brand.style {
            case .instagram:
                drawInstagramBadge(in: rect, cg: cg)
            case .google:
                color(0xFFFFFF).setFill()
                cg.fill(rect)
                drawSubtleBorder(in: rect, radius: radius)
                drawGoogleG(in: rect, cg: cg)
            case .microsoft:
                color(0xF4F4F6).setFill()
                cg.fill(rect)
                drawSubtleBorder(in: rect, radius: radius)
                drawMicrosoftSquares(in: rect, cg: cg)
            case .apple:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSymbol("apple.logo", in: rect, color: color(brand.fgHex), pointSize: size * 0.50)
            case .github:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawGitHubMark(in: rect, cg: cg, fill: color(brand.fgHex))
            case .slack:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSlackMark(in: rect, cg: cg)
            case .figma:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawFigmaMark(in: rect, cg: cg)
            case .youtube:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawPlayTriangle(in: rect, cg: cg, fill: .white)
            case .spotify:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSpotifyArcs(in: rect, cg: cg)
            case .vercel:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawUpTriangle(in: rect, cg: cg, fill: .white)
            case .supabase:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSymbol("bolt.fill", in: rect, color: color(brand.fgHex), pointSize: size * 0.48)
            case .cloudflare:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSymbol("cloud.fill", in: rect, color: color(brand.fgHex), pointSize: size * 0.48)
            case .amazon:
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawAmazonMark(in: rect, cg: cg)
            case let .text(str, fontSize, weight, serif):
                color(brand.bgHex).setFill()
                cg.fill(rect)
                if brand.bgHex == 0xFFFFFF {
                    drawSubtleBorder(in: rect, radius: radius)
                }
                let scaled = fontSize * (size / 38.0)
                let font: UIFont
                if serif, let desc = UIFont.systemFont(ofSize: scaled, weight: weight).fontDescriptor.withDesign(.serif) {
                    font = UIFont(descriptor: desc, size: scaled)
                } else {
                    font = UIFont.systemFont(ofSize: scaled, weight: weight)
                }
                drawCenteredText(str, in: rect, color: color(brand.fgHex), font: font)
            case let .symbol(symbolName):
                color(brand.bgHex).setFill()
                cg.fill(rect)
                drawSymbol(symbolName, in: rect, color: color(brand.fgHex), pointSize: size * 0.45)
            }
        }
    }

    // MARK: - Brand Vector Painters

    private static func drawInstagramBadge(in rect: CGRect, cg: CGContext) {
        let colors = [
            color(0xFEDA75).cgColor,
            color(0xFA7E1E).cgColor,
            color(0xD62976).cgColor,
            color(0x962FBF).cgColor,
            color(0x4F5BD5).cgColor,
        ] as CFArray
        let locations: [CGFloat] = [0.0, 0.25, 0.52, 0.78, 1.0]
        if let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: locations) {
            cg.drawLinearGradient(
                gradient,
                start: CGPoint(x: rect.minX, y: rect.maxY),
                end: CGPoint(x: rect.maxX, y: rect.minY),
                options: []
            )
        }

        let s = rect.width
        let inset = s * 0.22
        let strokeWidth = max(1.8, s * 0.068)
        let cameraRect = rect.insetBy(dx: inset, dy: inset)
        let cameraPath = UIBezierPath(roundedRect: cameraRect, cornerRadius: s * 0.16)
        UIColor.white.setStroke()
        cameraPath.lineWidth = strokeWidth
        cameraPath.stroke()

        let lensRadius = s * 0.135
        let lensRect = CGRect(
            x: rect.midX - lensRadius,
            y: rect.midY - lensRadius,
            width: lensRadius * 2,
            height: lensRadius * 2
        )
        let lensPath = UIBezierPath(ovalIn: lensRect)
        lensPath.lineWidth = strokeWidth
        lensPath.stroke()

        let dotRadius = s * 0.036
        let dotCenter = CGPoint(x: cameraRect.maxX - s * 0.115, y: cameraRect.minY + s * 0.115)
        let dotPath = UIBezierPath(
            ovalIn: CGRect(
                x: dotCenter.x - dotRadius,
                y: dotCenter.y - dotRadius,
                width: dotRadius * 2,
                height: dotRadius * 2
            )
        )
        UIColor.white.setFill()
        dotPath.fill()
    }

    private static func drawGoogleG(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        let center = CGPoint(x: rect.midX, y: rect.midY)
        let radius = s * 0.25
        let lineW = s * 0.115

        func arc(startDeg: CGFloat, endDeg: CGFloat, hex: UInt32) {
            let p = UIBezierPath(
                arcCenter: center,
                radius: radius,
                startAngle: startDeg * .pi / 180,
                endAngle: endDeg * .pi / 180,
                clockwise: true
            )
            p.lineWidth = lineW
            p.lineCapStyle = .butt
            color(hex).setStroke()
            p.stroke()
        }

        arc(startDeg: -42, endDeg: 42, hex: 0x4285F4)
        arc(startDeg: 42, endDeg: 145, hex: 0x34A853)
        arc(startDeg: 145, endDeg: 215, hex: 0xFBBC05)
        arc(startDeg: 215, endDeg: 320, hex: 0xEA4335)

        let bar = CGRect(x: center.x, y: center.y - lineW * 0.45, width: radius + lineW * 0.48, height: lineW * 0.90)
        color(0x4285F4).setFill()
        cg.fill(bar)
    }

    private static func drawMicrosoftSquares(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        let pad = s * 0.23
        let gap = s * 0.06
        let cell = (s - pad * 2 - gap) / 2
        let squares: [(CGFloat, CGFloat, UInt32)] = [
            (pad, pad, 0xF25022),
            (pad + cell + gap, pad, 0x7FBA00),
            (pad, pad + cell + gap, 0x00A4EF),
            (pad + cell + gap, pad + cell + gap, 0xFFB900),
        ]
        for (x, y, hex) in squares {
            color(hex).setFill()
            cg.fill(CGRect(x: x, y: y, width: cell, height: cell))
        }
    }

    // Same 32-point GitHub artwork as the Flutter brand badge, drawn offline.
    private static func drawGitHubMark(in rect: CGRect, cg: CGContext, fill: UIColor) {
        cg.saveGState()
        defer { cg.restoreGState() }
        cg.translateBy(x: rect.minX, y: rect.minY)
        cg.scaleBy(x: rect.width / 32, y: rect.height / 32)
        func curve(_ x1: CGFloat, _ y1: CGFloat, _ x2: CGFloat, _ y2: CGFloat, _ x: CGFloat, _ y: CGFloat) {
            cg.addCurve(to: CGPoint(x: x, y: y),
                        control1: CGPoint(x: x1, y: y1), control2: CGPoint(x: x2, y: y2))
        }

        cg.beginPath()
        cg.move(to: CGPoint(x: 16, y: 6.2))
        curve(10.5, 6.2, 6, 10.7, 6, 16.2)
        curve(6, 20.6, 8.9, 24.4, 12.8, 25.7)
        curve(13.3, 25.8, 13.5, 25.5, 13.5, 25.2)
        cg.addLine(to: CGPoint(x: 13.5, y: 23.4))
        curve(10.7, 24, 10.1, 22.1, 10.1, 22.1)
        curve(9.6, 20.9, 9, 20.6, 9, 20.6)
        curve(8.1, 20, 9.1, 20, 9.1, 20)
        curve(10.1, 20.1, 10.6, 21, 10.6, 21)
        curve(11.5, 22.5, 13, 22.1, 13.5, 21.8)
        curve(13.6, 21.2, 13.8, 20.7, 14.1, 20.5)
        curve(11.9, 20.2, 9.5, 19.4, 9.5, 15.5)
        curve(9.5, 14.4, 9.9, 13.5, 10.5, 12.8)
        curve(10.4, 12.5, 10.1, 11.5, 10.6, 10.1)
        curve(10.6, 10.1, 11.4, 9.8, 13.4, 11.1)
        curve(15.04, 10.65, 16.76, 10.65, 18.4, 11.1)
        curve(20.3, 9.8, 21.2, 10.1, 21.2, 10.1)
        curve(21.7, 11.5, 21.4, 12.5, 21.3, 12.8)
        curve(21.9, 13.5, 22.3, 14.4, 22.3, 15.5)
        curve(22.3, 19.4, 20, 20.2, 17.7, 20.5)
        curve(18.1, 20.8, 18.4, 21.4, 18.4, 22.4)
        cg.addLine(to: CGPoint(x: 18.4, y: 25.2))
        curve(18.4, 25.5, 18.6, 25.8, 19.1, 25.7)
        curve(23.1, 24.4, 25.9, 20.6, 25.9, 16.2)
        curve(25.9, 10.7, 21.4, 6.2, 15.9, 6.2)
        cg.closePath()
        cg.setFillColor(fill.cgColor)
        cg.fillPath(using: .evenOdd)
    }

    private static func drawSlackMark(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        let c = CGPoint(x: rect.midX, y: rect.midY)
        let d = s * 0.14
        let r = s * 0.095
        let dots: [(CGFloat, CGFloat, UInt32)] = [
            (c.x - d, c.y - d, 0x36C5F0),
            (c.x + d, c.y - d, 0x2EB67D),
            (c.x + d, c.y + d, 0xECB22E),
            (c.x - d, c.y + d, 0xE01E5A),
        ]
        for (x, y, hex) in dots {
            color(hex).setFill()
            cg.fillEllipse(in: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2))
        }
    }

    private static func drawFigmaMark(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        let r = s * 0.115
        let leftX = rect.midX - r
        let rightX = rect.midX + r
        let topY = rect.midY - r * 2
        let midY = rect.midY
        let botY = rect.midY + r * 2
        let parts: [(CGFloat, CGFloat, UInt32)] = [
            (leftX, topY, 0xF24E1E),
            (rightX, topY, 0xFF7262),
            (leftX, midY, 0xA259FF),
            (rightX, midY, 0x1ABCFE),
            (leftX, botY, 0x0ACF83),
        ]
        for (x, y, hex) in parts {
            color(hex).setFill()
            cg.fillEllipse(in: CGRect(x: x - r, y: y - r, width: r * 2, height: r * 2))
        }
    }

    private static func drawPlayTriangle(in rect: CGRect, cg: CGContext, fill: UIColor) {
        let s = rect.width
        let path = UIBezierPath()
        path.move(to: CGPoint(x: rect.midX - s * 0.12, y: rect.midY - s * 0.17))
        path.addLine(to: CGPoint(x: rect.midX + s * 0.19, y: rect.midY))
        path.addLine(to: CGPoint(x: rect.midX - s * 0.12, y: rect.midY + s * 0.17))
        path.close()
        fill.setFill()
        path.fill()
    }

    private static func drawUpTriangle(in rect: CGRect, cg: CGContext, fill: UIColor) {
        let s = rect.width
        let path = UIBezierPath()
        path.move(to: CGPoint(x: rect.midX, y: rect.midY - s * 0.21))
        path.addLine(to: CGPoint(x: rect.midX + s * 0.23, y: rect.midY + s * 0.18))
        path.addLine(to: CGPoint(x: rect.midX - s * 0.23, y: rect.midY + s * 0.18))
        path.close()
        fill.setFill()
        path.fill()
    }

    private static func drawSpotifyArcs(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        UIColor.white.setStroke()
        let configs: [(CGFloat, CGFloat, CGFloat)] = [
            (-0.10, 0.26, s * 0.068),
            (0.03, 0.21, s * 0.058),
            (0.15, 0.16, s * 0.050),
        ]
        for (yOff, halfW, width) in configs {
            let p = UIBezierPath()
            let y = rect.midY + s * yOff
            p.move(to: CGPoint(x: rect.midX - s * halfW, y: y + s * 0.03))
            p.addQuadCurve(
                to: CGPoint(x: rect.midX + s * halfW, y: y + s * 0.05),
                controlPoint: CGPoint(x: rect.midX, y: y - s * 0.07)
            )
            p.lineWidth = width
            p.lineCapStyle = .round
            p.stroke()
        }
    }

    private static func drawAmazonMark(in rect: CGRect, cg: CGContext) {
        let s = rect.width
        let letterRect = CGRect(x: rect.minX, y: rect.minY - s * 0.08, width: s, height: s)
        drawCenteredText("a", in: letterRect, color: .white, font: .systemFont(ofSize: s * 0.56, weight: .black))
        let smile = UIBezierPath()
        smile.move(to: CGPoint(x: rect.midX - s * 0.24, y: rect.midY + s * 0.19))
        smile.addQuadCurve(
            to: CGPoint(x: rect.midX + s * 0.24, y: rect.midY + s * 0.17),
            controlPoint: CGPoint(x: rect.midX, y: rect.midY + s * 0.34)
        )
        color(0xFF9900).setStroke()
        smile.lineWidth = max(2.0, s * 0.065)
        smile.lineCapStyle = .round
        smile.stroke()
    }

    private static func drawSubtleBorder(in rect: CGRect, radius: CGFloat) {
        let border = UIBezierPath(roundedRect: rect.insetBy(dx: 0.5, dy: 0.5), cornerRadius: radius)
        UIColor.black.withAlphaComponent(0.09).setStroke()
        border.lineWidth = 1
        border.stroke()
    }

    private static func drawSymbol(_ name: String, in rect: CGRect, color: UIColor, pointSize: CGFloat) {
        let cfg = UIImage.SymbolConfiguration(pointSize: pointSize, weight: .semibold)
        guard let img = UIImage(systemName: name, withConfiguration: cfg)?.withTintColor(color, renderingMode: .alwaysOriginal) else {
            return
        }
        let imgSize = img.size
        let origin = CGPoint(x: rect.midX - imgSize.width / 2, y: rect.midY - imgSize.height / 2)
        img.draw(at: origin)
    }

    private static func drawCenteredText(_ text: String, in rect: CGRect, color: UIColor, font: UIFont) {
        let attrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: color,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let drawRect = CGRect(
            x: rect.midX - size.width / 2,
            y: rect.midY - size.height / 2,
            width: size.width,
            height: size.height
        )
        (text as NSString).draw(in: drawRect, withAttributes: attrs)
    }

    private static func monogramLetters(title: String, domain: String) -> String {
        let raw = title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? domain : title
        let clean = AutofillSearch.stripUrlPrefix(raw)
        let parts = clean.split(whereSeparator: { $0.isWhitespace || $0 == "." || $0 == "_" || $0 == "-" })
        if parts.count >= 2, let a = parts[0].first, let b = parts[1].first {
            return "\(a)\(b)".uppercased()
        }
        if clean.count >= 2 {
            let first = clean[clean.startIndex]
            let second = clean[clean.index(after: clean.startIndex)]
            return "\(first.uppercased())\(second.lowercased())"
        }
        if let first = clean.first {
            return String(first).uppercased()
        }
        return "LV"
    }

    private static func fnv1a(_ text: String) -> UInt32 {
        var hash: UInt32 = 2166136261
        for b in text.utf8 {
            hash ^= UInt32(b)
            hash = hash &* 16777619
        }
        return hash
    }

    private static func color(_ hex: UInt32) -> UIColor {
        UIColor(
            red: CGFloat((hex >> 16) & 0xFF) / 255.0,
            green: CGFloat((hex >> 8) & 0xFF) / 255.0,
            blue: CGFloat(hex & 0xFF) / 255.0,
            alpha: 1.0
        )
    }
}
