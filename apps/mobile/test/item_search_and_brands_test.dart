import 'package:material_ui/material_ui.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/item_search.dart';
import 'package:mobile/widgets/brand_badge.dart';

MobileItemSummary _item({
  required String id,
  required String title,
  String kind = 'login',
  String username = '',
  List<String> urls = const [],
  List<String> tags = const [],
  bool favorite = false,
}) {
  return MobileItemSummary(
    id: id,
    vaultId: 'vault-1',
    title: title,
    kind: kind,
    username: username,
    urls: urls,
    tags: tags,
    favorite: favorite,
    archived: false,
    deleted: false,
    hasPassword: true,
    hasTotp: false,
    hasPasskey: false,
    updatedMs: BigInt.from(1700000000000),
    subtitle: username,
    cardNetwork: '',
  );
}

void main() {
  group('item_search (aligned with Mac Desktop)', () {
    test('ranks prefix title matches above substring/URL/tag matches', () {
      final items = [
        _item(
          id: 'note',
          title: 'Setup CLI guide',
          kind: 'secure_note',
          tags: ['install'],
        ),
        _item(
          id: 'host',
          title: 'http://example-hosting.test',
          username: 'admin',
          urls: ['https://example-hosting.test/install'],
        ),
        _item(
          id: 'ig-url',
          title: 'www.instagram.com',
          username: 'bob@example.com',
          urls: ['https://www.instagram.com'],
        ),
        _item(
          id: 'ig-main',
          title: 'Instagram',
          username: 'alice@example.com',
          urls: ['https://instagram.com'],
        ),
      ];

      final ranked = rankItemsForSearch(items, 'insta');
      expect(ranked.map((e) => e.id).toList(), ['ig-main', 'ig-url', 'host', 'note']);
    });

    test('supports accent-insensitive and multi-token AND search', () {
      final items = [
        _item(
          id: 'bank',
          title: 'Crédit Agricole',
          username: 'perso@example.com',
          urls: ['https://credit-agricole.example'],
        ),
        _item(
          id: 'other',
          title: 'Credit Mutuel',
          username: 'pro@example.com',
        ),
      ];

      final ranked = rankItemsForSearch(items, 'credit perso');
      expect(ranked.map((e) => e.id).toList(), ['bank']);
    });

    test('sorts empty query alphabetically ignoring protocol and www prefix', () {
      final items = [
        _item(id: '3', title: 'https://www.monapp.example', username: 'zoe'),
        _item(id: '2', title: 'Instagram', username: 'charlie'),
        _item(id: '1', title: 'www.instagram.com', username: 'alice'),
        _item(id: '4', title: 'Apple', username: 'alice'),
      ];

      final ranked = rankItemsForSearch(items, '');
      expect(ranked.map((e) => e.id).toList(), ['4', '1', '2', '3']);
    });

    test('breaks equal search scores with favorite then A-Z username', () {
      final items = [
        _item(id: 'b', title: 'Instagram', username: 'zoe@example.com', favorite: false),
        _item(id: 'a', title: 'Instagram', username: 'alice@example.com', favorite: false),
        _item(id: 'fav', title: 'Instagram', username: 'marc@example.com', favorite: true),
      ];

      final ranked = rankItemsForSearch(items, 'instagram');
      expect(ranked.map((e) => e.id).toList(), ['fav', 'a', 'b']);
    });
  });

  group('brand_badge offline catalog', () {
    test('detects brands by URL host, subdomain, and title word boundary', () {
      expect(detectBrand(title: 'Perso', urls: ['https://www.instagram.com/login'])?.id, 'instagram');
      expect(detectBrand(title: 'Cloud', urls: ['https://dash.cloudflare.com'])?.id, 'cloudflare');
      expect(detectBrand(title: 'AWS', urls: ['https://console.aws.amazon.com'])?.id, 'amazon');
      expect(detectBrand(title: 'Compte Google', urls: const [])?.id, 'google');
      expect(detectBrand(title: 'Microsoft 365', urls: const [])?.id, 'microsoft');
      expect(detectBrand(title: 'MonApp Intranet', urls: ['https://intranet.monapp.example']), isNull);
    });

    testWidgets('renders SVG logo when showWebsiteIcons is true', (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: ItemBrandBadge(
              kind: 'login',
              title: 'Instagram',
              urls: ['https://instagram.com'],
              showWebsiteIcons: true,
            ),
          ),
        ),
      );
      expect(find.byType(SvgPicture), findsOneWidget);
    });

    testWidgets('renders colored monogram for unknown site when showWebsiteIcons is true', (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: ItemBrandBadge(
              kind: 'login',
              title: 'MonApp Portail',
              urls: ['https://portail.monapp.example'],
              showWebsiteIcons: true,
            ),
          ),
        ),
      );
      expect(find.text('MP'), findsOneWidget);
      expect(find.byType(SvgPicture), findsNothing);
    });

    testWidgets('falls back to category icon when showWebsiteIcons is false', (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: ItemBrandBadge(
              kind: 'login',
              title: 'Instagram',
              urls: ['https://instagram.com'],
              showWebsiteIcons: false,
            ),
          ),
        ),
      );
      expect(find.byType(SvgPicture), findsNothing);
      final art = tester.widget<Image>(find.byType(Image));
      expect((art.image as AssetImage).assetName, 'assets/kinds/login.png');
    });

    testWidgets('every brand in the 50-brand catalog renders cleanly', (tester) async {
      expect(kBrandCatalog.length, greaterThanOrEqualTo(45));
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: Wrap(
                children: [
                  for (final brand in kBrandCatalog)
                    ItemBrandBadge(
                      kind: 'login',
                      title: brand.name,
                      urls: brand.domains.isNotEmpty ? ['https://${brand.domains.first}'] : const [],
                      showWebsiteIcons: true,
                    ),
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });
  });
}
