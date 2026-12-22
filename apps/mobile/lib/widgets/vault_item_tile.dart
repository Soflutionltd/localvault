import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/src/rust/api/vault.dart' show MobileItemSummary;
import 'package:mobile/widgets/brand_badge.dart';
import 'package:mobile/widgets/card_network_badge.dart';

class VaultItemTile extends StatelessWidget {
  final MobileItemSummary item;
  final VoidCallback onTap;
  final bool showWebsiteIcons;
  final bool showFavBadge;

  const VaultItemTile({
    super.key,
    required this.item,
    required this.onTap,
    required this.showWebsiteIcons,
    this.showFavBadge = false,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final cat = categoryMetaOf(item.kind);
    return InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
        child: Row(
          children: [
            Stack(
              clipBehavior: Clip.none,
              children: [
                CardNetworkBadge(
                  network: item.kind == 'card' ? item.cardNetwork : '',
                  size: 40,
                  borderRadius: 11,
                  fallback: ItemBrandBadge(
                    kind: item.kind,
                    title: item.title,
                    urls: item.urls,
                    showWebsiteIcons: showWebsiteIcons,
                    size: 40,
                    borderRadius: 11,
                  ),
                ),
                if (showFavBadge || item.favorite)
                  Positioned(
                    right: -3,
                    bottom: -3,
                    child: Container(
                      width: 16,
                      height: 16,
                      decoration: const BoxDecoration(color: Colors.amber, shape: BoxShape.circle),
                      child: const Icon(Icons.star_rounded, size: 11, color: Colors.white),
                    ),
                  ),
              ],
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    item.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    item.subtitle.isNotEmpty ? item.subtitle : cat.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ),
            if (item.hasTotp)
              Container(
                margin: const EdgeInsets.only(right: 6),
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(6),
                ),
                child: Text(
                  '2FA',
                  style: TextStyle(
                    fontSize: 10.5,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.3,
                    color: scheme.onSurfaceVariant,
                  ),
                ),
              ),
            Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant, size: 20),
          ],
        ),
      ),
    );
  }
}
