import 'package:mobile/src/rust/api/vault.dart';

const Map<String, String> _diacriticMap = {
  'à': 'a', 'á': 'a', 'â': 'a', 'ã': 'a', 'ä': 'a', 'å': 'a',
  'ç': 'c',
  'è': 'e', 'é': 'e', 'ê': 'e', 'ë': 'e',
  'ì': 'i', 'í': 'i', 'î': 'i', 'ï': 'i',
  'ñ': 'n',
  'ò': 'o', 'ó': 'o', 'ô': 'o', 'õ': 'o', 'ö': 'o', 'ø': 'o',
  'ù': 'u', 'ú': 'u', 'û': 'u', 'ü': 'u',
  'ý': 'y', 'ÿ': 'y',
  'œ': 'oe', 'æ': 'ae',
};

final RegExp _protocolPrefixRe = RegExp(r'^https?://', caseSensitive: false);
final RegExp _wwwPrefixRe = RegExp(r'^www\.', caseSensitive: false);
final RegExp _nonAlnumRe = RegExp(r'[^a-z0-9]+');
final RegExp _hostStopRe = RegExp(r'[/?#:]');
final RegExp _rootDomainRe = RegExp(r'^([a-z0-9-]+)\.[a-z]{2,}$');
final RegExp _whitespaceRe = RegExp(r'\s+');

String normalizeSearchText(String raw) {
  final lower = raw.toLowerCase().trim();
  if (lower.isEmpty) return '';
  final buf = StringBuffer();
  for (var i = 0; i < lower.length; i++) {
    final ch = lower[i];
    buf.write(_diacriticMap[ch] ?? ch);
  }
  return buf.toString();
}

String stripUrlPrefix(String raw) {
  return raw.trim().replaceFirst(_protocolPrefixRe, '').replaceFirst(_wwwPrefixRe, '');
}

String extractHostClean(String raw) {
  final stripped = stripUrlPrefix(raw);
  final idx = stripped.indexOf(_hostStopRe);
  final host = idx >= 0 ? stripped.substring(0, idx) : stripped;
  return host.toLowerCase();
}

/// Computes relevance score for a vault item against a search query,
/// aligned with Desktop (`scoreItemForSearch` in `apps/desktop/ui/app.js`).
/// Higher is more relevant; 0 means no match across all query tokens.
int scoreItemForSearch(MobileItemSummary item, String query) {
  final normalized = normalizeSearchText(query);
  if (normalized.isEmpty) return 0;
  final tokens = normalized.split(_whitespaceRe).where((t) => t.isNotEmpty).toList();
  if (tokens.isEmpty) return 0;

  final title = normalizeSearchText(item.title);
  final titleClean = stripUrlPrefix(title);
  final titleWords = titleClean.split(_nonAlnumRe).where((w) => w.isNotEmpty).toList();
  final user = normalizeSearchText(item.username);
  final tags = item.tags.map(normalizeSearchText).where((t) => t.isNotEmpty).toList();

  var total = 0;
  for (final token in tokens) {
    var best = 0;
    if (title.isNotEmpty) {
      if (title == token || titleClean == token) {
        best = 1000;
      } else if (title.startsWith(token) || titleClean.startsWith(token)) {
        if (880 > best) best = 880;
      } else if (titleWords.any((w) => w.startsWith(token))) {
        if (640 > best) best = 640;
      } else if (title.contains(token)) {
        if (460 > best) best = 460;
      }
    }

    for (final rawUrl in item.urls) {
      final host = extractHostClean(rawUrl);
      final dotIdx = host.indexOf('.');
      final rootLabel = dotIdx >= 0 ? host.substring(0, dotIdx) : host;
      if (host.isNotEmpty) {
        if (host == token || rootLabel == token) {
          if (960 > best) best = 960;
        } else if (host.startsWith(token) || rootLabel.startsWith(token)) {
          if (820 > best) best = 820;
        } else if (host.contains(token)) {
          if (580 > best) best = 580;
        } else if (normalizeSearchText(rawUrl).contains(token)) {
          if (320 > best) best = 320;
        }
      }
    }

    if (user.isNotEmpty) {
      if (user == token) {
        if (520 > best) best = 520;
      } else if (user.startsWith(token)) {
        if (380 > best) best = 380;
      } else if (user.contains(token)) {
        if (260 > best) best = 260;
      }
    }

    for (final tag in tags) {
      if (tag == token) {
        if (300 > best) best = 300;
      } else if (tag.startsWith(token)) {
        if (220 > best) best = 220;
      } else if (tag.contains(token)) {
        if (140 > best) best = 140;
      }
    }

    if (best == 0) return 0;
    total += best;
  }

  if (item.favorite) total += 20;
  return total;
}

/// Groups domain variants like "Instagram" and "www.instagram.com" together.
String normalizedAlphaTitle(String raw) {
  final cleaned = stripUrlPrefix(normalizeSearchText(raw));
  final match = _rootDomainRe.firstMatch(cleaned);
  return match != null ? match.group(1)! : cleaned;
}

int compareItemsAlphabetically(MobileItemSummary a, MobileItemSummary b) {
  final titleCmp = normalizedAlphaTitle(a.title).compareTo(normalizedAlphaTitle(b.title));
  if (titleCmp != 0) return titleCmp;
  final userCmp = normalizeSearchText(a.username).compareTo(normalizeSearchText(b.username));
  if (userCmp != 0) return userCmp;
  final rawCmp = normalizeSearchText(a.title).compareTo(normalizeSearchText(b.title));
  if (rawCmp != 0) return rawCmp;
  final urlA = a.urls.isNotEmpty ? a.urls.first.toLowerCase() : '';
  final urlB = b.urls.isNotEmpty ? b.urls.first.toLowerCase() : '';
  return urlA.compareTo(urlB);
}

List<MobileItemSummary> rankItemsForSearch(List<MobileItemSummary> items, String query) {
  final trimmed = query.trim();
  if (trimmed.isEmpty) {
    final sorted = [...items]..sort(compareItemsAlphabetically);
    return sorted;
  }
  final scored = <(MobileItemSummary, int)>[];
  for (final item in items) {
    final score = scoreItemForSearch(item, trimmed);
    if (score > 0) scored.add((item, score));
  }
  scored.sort((a, b) {
    if (b.$2 != a.$2) return b.$2.compareTo(a.$2);
    return compareItemsAlphabetically(a.$1, b.$1);
  });
  return [for (final entry in scored) entry.$1];
}
