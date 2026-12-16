import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/vault_art.dart';

String vaultIconError(Object error) {
  final message = error.toString();
  if (WidgetsBinding.instance.platformDispatcher.locale.languageCode != 'fr') {
    return message;
  }
  return switch (message) {
    'Invalid vault icon' => 'Icône de coffre invalide',
    'Vault unavailable' => 'Coffre indisponible',
    _ => message,
  };
}

class VaultIcon extends StatelessWidget {
  final String slug;
  final double size;

  const VaultIcon(this.slug, {super.key, required this.size});

  @override
  Widget build(BuildContext context) {
    return Image.asset(
      'assets/vaults/$slug.webp',
      width: size,
      height: size,
      excludeFromSemantics: true,
    );
  }
}

class VaultIconPicker extends StatelessWidget {
  final String selected;
  final ValueChanged<String> onSelected;

  const VaultIconPicker({
    super.key,
    required this.selected,
    required this.onSelected,
  });

  @override
  Widget build(BuildContext context) {
    final french =
        WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
    final accent = Theme.of(context).colorScheme.primary;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        for (final slug in vaultArtwork)
          Semantics(
            button: true,
            selected: selected == slug,
            label: french
                ? vaultArtFrenchLabels[slug]
                : slug.replaceAll('-', ' '),
            child: GestureDetector(
              onTap: () => onSelected(slug),
              child: Container(
                width: 42,
                height: 42,
                decoration: BoxDecoration(
                  color: selected == slug
                      ? accent.withValues(alpha: 0.12)
                      : null,
                  borderRadius: BorderRadius.circular(11),
                  border: selected == slug
                      ? Border.all(color: accent, width: 2)
                      : null,
                ),
                child: Center(child: VaultIcon(slug, size: 28)),
              ),
            ),
          ),
      ],
    );
  }
}
