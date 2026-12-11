import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/password_tools.dart';

enum _GeneratorMode { random, memorable, pin }

/// Inline password generator bottom sheet (Aléatoire / Mémorisable / Code PIN).
/// Returns the selected password string when the user taps "Utiliser", or `null` if dismissed.
Future<String?> showPasswordGeneratorSheet(BuildContext context) {
  return showModalBottomSheet<String>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (_) => const PasswordGeneratorSheet(),
  );
}

class PasswordGeneratorSheet extends StatefulWidget {
  final bool standalone;
  final void Function(String password)? onCopied;

  const PasswordGeneratorSheet({
    super.key,
    this.standalone = false,
    this.onCopied,
  });

  @override
  State<PasswordGeneratorSheet> createState() => _PasswordGeneratorSheetState();
}

class _PasswordGeneratorSheetState extends State<PasswordGeneratorSheet> {
  _GeneratorMode _mode = _GeneratorMode.random;
  int _randomLength = 20;
  bool _digits = true;
  bool _symbols = true;

  int _wordCount = 4;
  String _separator = '-';
  bool _capitalize = true;
  bool _includeDigit = true;

  int _pinLength = 6;

  String _password = '';

  @override
  void initState() {
    super.initState();
    _regenerate();
  }

  Future<void> _regenerate() async {
    if (_mode == _GeneratorMode.random) {
      try {
        final pw = await generatePassword(
          length: BigInt.from(_randomLength),
          digits: _digits,
          symbols: _symbols,
        );
        if (mounted) setState(() => _password = pw);
      } catch (_) {}
    } else if (_mode == _GeneratorMode.memorable) {
      setState(() {
        _password = generateMemorablePassword(
          words: _wordCount,
          separator: _separator,
          capitalize: _capitalize,
          includeDigit: _includeDigit,
        );
      });
    } else {
      setState(() {
        _password = generatePinCode(length: _pinLength);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final strength = evaluatePasswordStrength(_password);
    final cardBg = isDark ? const Color(0xFF1C1E24) : const Color(0xFFF3F4F6);

    return SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(20, 4, 20, 22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (!widget.standalone) ...[
              Row(
                children: [
                  const Expanded(
                    child: Text(
                      'Générateur de mot de passe',
                      style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Régénérer',
                    icon: const Icon(Icons.refresh_rounded),
                    onPressed: _regenerate,
                  ),
                ],
              ),
              const SizedBox(height: 10),
            ],
            // Color-coded password preview + strength bar
            Container(
              padding: const EdgeInsets.fromLTRB(16, 16, 12, 14),
              decoration: BoxDecoration(
                color: cardBg,
                borderRadius: BorderRadius.circular(14),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Expanded(
                        child: _password.isEmpty
                            ? const SizedBox(
                                height: 24,
                                width: 24,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              )
                            : SelectableText.rich(
                                TextSpan(
                                  children: buildColoredPasswordSpans(
                                    _password,
                                    letterColor: scheme.onSurface,
                                    fontSize: 17.5,
                                  ),
                                ),
                              ),
                      ),
                      if (widget.standalone)
                        IconButton(
                          tooltip: 'Régénérer',
                          icon: const Icon(Icons.refresh_rounded, size: 20),
                          onPressed: _regenerate,
                        ),
                    ],
                  ),
                  if (strength.score > 0) ...[
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        Expanded(
                          child: ClipRRect(
                            borderRadius: BorderRadius.circular(999),
                            child: LinearProgressIndicator(
                              value: strength.progress,
                              minHeight: 5,
                              backgroundColor: scheme.outlineVariant.withValues(alpha: 0.35),
                              valueColor: AlwaysStoppedAnimation<Color>(strength.color),
                            ),
                          ),
                        ),
                        const SizedBox(width: 10),
                        Text(
                          strength.label,
                          style: TextStyle(
                            fontSize: 12,
                            fontWeight: FontWeight.w700,
                            color: strength.color,
                          ),
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            ),
            const SizedBox(height: 14),
            SegmentedButton<_GeneratorMode>(
              showSelectedIcon: false,
              segments: const [
                ButtonSegment(value: _GeneratorMode.random, label: Text('Aléatoire')),
                ButtonSegment(value: _GeneratorMode.memorable, label: Text('Mémorisable')),
                ButtonSegment(value: _GeneratorMode.pin, label: Text('Code PIN')),
              ],
              selected: {_mode},
              onSelectionChanged: (sel) {
                setState(() => _mode = sel.first);
                _regenerate();
              },
            ),
            const SizedBox(height: 14),
            if (_mode == _GeneratorMode.random) ...[
              _SliderOptionRow(
                label: 'Longueur',
                valueLabel: '$_randomLength',
                value: _randomLength.toDouble(),
                min: 8,
                max: 48,
                divisions: 40,
                onChanged: (v) {
                  setState(() => _randomLength = v.round());
                  _regenerate();
                },
              ),
              SwitchListTile.adaptive(
                contentPadding: EdgeInsets.zero,
                title: const Text('Chiffres (0-9)'),
                value: _digits,
                onChanged: (v) {
                  setState(() => _digits = v);
                  _regenerate();
                },
              ),
              SwitchListTile.adaptive(
                contentPadding: EdgeInsets.zero,
                title: const Text('Symboles (!@#\$…)'),
                value: _symbols,
                onChanged: (v) {
                  setState(() => _symbols = v);
                  _regenerate();
                },
              ),
            ] else if (_mode == _GeneratorMode.memorable) ...[
              _SliderOptionRow(
                label: 'Nombre de mots',
                valueLabel: '$_wordCount',
                value: _wordCount.toDouble(),
                min: 3,
                max: 8,
                divisions: 5,
                onChanged: (v) {
                  setState(() => _wordCount = v.round());
                  _regenerate();
                },
              ),
              const SizedBox(height: 6),
              Row(
                children: [
                  const Text('Séparateur', style: TextStyle(fontSize: 14, fontWeight: FontWeight.w500)),
                  const Spacer(),
                  for (final sep in const [('-', '-'), ('_', '_'), ('.', '.'), (' ', 'Espace')])
                    Padding(
                      padding: const EdgeInsets.only(left: 6),
                      child: ChoiceChip(
                        label: Text(sep.$2, style: const TextStyle(fontSize: 12.5)),
                        selected: _separator == sep.$1,
                        visualDensity: VisualDensity.compact,
                        onSelected: (_) {
                          setState(() => _separator = sep.$1);
                          _regenerate();
                        },
                      ),
                    ),
                ],
              ),
              SwitchListTile.adaptive(
                contentPadding: EdgeInsets.zero,
                title: const Text('Majuscule en début de mot'),
                value: _capitalize,
                onChanged: (v) {
                  setState(() => _capitalize = v);
                  _regenerate();
                },
              ),
              SwitchListTile.adaptive(
                contentPadding: EdgeInsets.zero,
                title: const Text('Ajouter un chiffre'),
                value: _includeDigit,
                onChanged: (v) {
                  setState(() => _includeDigit = v);
                  _regenerate();
                },
              ),
            ] else ...[
              _SliderOptionRow(
                label: 'Chiffres du code PIN',
                valueLabel: '$_pinLength',
                value: _pinLength.toDouble(),
                min: 4,
                max: 12,
                divisions: 8,
                onChanged: (v) {
                  setState(() => _pinLength = v.round());
                  _regenerate();
                },
              ),
            ],
            const SizedBox(height: 16),
            Row(
              children: [
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: _password.isEmpty
                        ? null
                        : () async {
                            await BiometricStore.copySecretWithAutoClear(_password);
                            if (widget.onCopied != null) {
                              widget.onCopied!(_password);
                            } else if (context.mounted) {
                              ScaffoldMessenger.of(context).showSnackBar(
                                const SnackBar(
                                  content: Text('Mot de passe copié.'),
                                  duration: Duration(seconds: 2),
                                ),
                              );
                            }
                          },
                    icon: const Icon(Icons.copy_rounded, size: 18),
                    label: const Text('Copier'),
                  ),
                ),
                if (!widget.standalone) ...[
                  const SizedBox(width: 10),
                  Expanded(
                    child: FilledButton.icon(
                      onPressed: _password.isEmpty
                          ? null
                          : () => Navigator.of(context).pop(_password),
                      icon: const Icon(Icons.check_rounded, size: 18),
                      label: const Text('Utiliser'),
                    ),
                  ),
                ] else ...[
                  const SizedBox(width: 10),
                  Expanded(
                    child: FilledButton.icon(
                      onPressed: _regenerate,
                      icon: const Icon(Icons.refresh_rounded, size: 18),
                      label: const Text('Régénérer'),
                    ),
                  ),
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _SliderOptionRow extends StatelessWidget {
  final String label;
  final String valueLabel;
  final double value;
  final double min;
  final double max;
  final int divisions;
  final ValueChanged<double> onChanged;

  const _SliderOptionRow({
    required this.label,
    required this.valueLabel,
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.onChanged,
  });

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Text(
          '$label : $valueLabel',
          style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w500),
        ),
        Expanded(
          child: Slider(
            value: value,
            min: min,
            max: max,
            divisions: divisions,
            onChanged: onChanged,
          ),
        ),
      ],
    );
  }
}
