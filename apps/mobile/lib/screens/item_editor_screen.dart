import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/widgets/vault_icon.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/password_tools.dart';
import 'package:mobile/utils/recovery_codes.dart';
import 'package:mobile/widgets/password_generator_sheet.dart';

// The editor exposes only the first website. Keep every other saved address.
List<String> editedItemUrls(String first, List<String> existing) {
  final primary = first.trim();
  return [
    if (primary.isNotEmpty) primary,
    ...existing.skip(1).where((url) => url != primary),
  ];
}

class ItemEditorScreen extends StatefulWidget {
  final List<MobileVault> vaults;
  final String initialVaultId;
  final MobileItemDetail? existing;
  final ItemTemplate? initialTemplate;
  final String? prefilledTitle;
  final String? prefilledUrl;
  final MobileAccount? activeAccount;
  final Map<String, VaultCustomMeta> vaultMeta;

  const ItemEditorScreen({
    super.key,
    required this.vaults,
    required this.initialVaultId,
    this.existing,
    this.initialTemplate,
    this.prefilledTitle,
    this.prefilledUrl,
    this.activeAccount,
    this.vaultMeta = const {},
  });

  @override
  State<ItemEditorScreen> createState() => _ItemEditorScreenState();
}

class _EditableField {
  final TextEditingController nameCtrl;
  final TextEditingController valueCtrl;
  String kind;
  String section;
  final bool optional;
  bool isObscured = true;

  ItemFieldSlot get slot => itemFieldSlot(kind, nameCtrl.text, section);
  bool get isSecret => kind == 'password' || kind == 'security' || kind == 'concealed';

  _EditableField({
    required String name,
    required String value,
    required this.kind,
    required this.section,
    this.optional = false,
  })  : nameCtrl = TextEditingController(text: name),
        valueCtrl = TextEditingController(text: value);

  void dispose() {
    nameCtrl.dispose();
    valueCtrl.dispose();
  }
}

class _ItemEditorScreenState extends State<ItemEditorScreen> {
  late String _kind;
  late String _vaultId;
  late bool _favorite;
  late final TextEditingController _titleCtrl;
  late final TextEditingController _usernameCtrl;
  late final TextEditingController _passwordCtrl;
  late final TextEditingController _urlCtrl;
  late final TextEditingController _totpCtrl;
  late final TextEditingController _recoveryCodesCtrl;
  final Set<String> _usedRecoveryCodes = <String>{};
  late final TextEditingController _tagsCtrl;
  late final TextEditingController _notesCtrl;
  final _scroll = ScrollController();
  final List<_EditableField> _fields = [];
  String _ssoProvider = '';
  String _autofillRule = 'default'; // 'default' | 'exact' | 'never'
  bool _saving = false;
  bool _obscurePassword = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    final ex = widget.existing;
    final tpl = widget.initialTemplate;
    _kind = ex?.kind ?? tpl?.kind ?? 'login';
    _vaultId = ex?.vaultId ?? widget.initialVaultId;
    _favorite = ex?.favorite ?? false;
    _titleCtrl = TextEditingController(text: ex?.title ?? widget.prefilledTitle ?? '');
    _usernameCtrl = TextEditingController(text: ex?.username ?? '');
    _passwordCtrl = TextEditingController(text: ex?.password ?? '');
    _urlCtrl = TextEditingController(
      text: ex != null && ex.urls.isNotEmpty
          ? ex.urls.first
          : (widget.prefilledUrl ?? ''),
    );
    _totpCtrl = TextEditingController(text: ex?.totpUri ?? '');
    _tagsCtrl = TextEditingController(text: ex?.tags.join(', ') ?? '');
    _notesCtrl = TextEditingController(text: ex?.notes ?? '');

    final initialFields = ex?.customFields ??
        (tpl != null && tpl.defaultFields.isNotEmpty
            ? tpl.defaultFields
            : defaultFieldsForKind(_kind));
    final initialRecovery = <RecoveryCodeEntry>[];
    for (final f in _editorFields(initialFields)) {
      if (f.kind == 'recovery_codes') {
        final parsed = parseRecoveryCodes(f.value);
        initialRecovery.addAll(parsed);
        for (final entry in parsed) {
          if (entry.used) _usedRecoveryCodes.add(entry.code);
        }
        continue;
      }
      if (f.kind == 'sso_provider') {
        _ssoProvider = f.value.trim();
        continue;
      }
      if (f.kind == 'autofill_rule') {
        final norm = f.value.trim().toLowerCase();
        if (norm == 'exact' || norm == 'never') {
          _autofillRule = norm;
        }
        continue;
      }
      if (f.kind == 'strict_host_match') {
        if (f.value.trim().toLowerCase() == 'true' || f.value.trim() == '1') {
          _autofillRule = 'exact';
        }
        continue;
      }
      _fields.add(
        _EditableField(
          name: f.name,
          value: f.value,
          kind: f.kind,
          section: f.section,
        ),
      );
    }
    _recoveryCodesCtrl = TextEditingController(
      text: initialRecovery.map((e) => e.code).join('\n'),
    );
    _passwordCtrl.addListener(_onPasswordChanged);
  }

  void _onPasswordChanged() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _passwordCtrl.removeListener(_onPasswordChanged);
    _scroll.dispose();
    _titleCtrl.dispose();
    _usernameCtrl.dispose();
    _passwordCtrl.dispose();
    _urlCtrl.dispose();
    _totpCtrl.dispose();
    _recoveryCodesCtrl.dispose();
    _tagsCtrl.dispose();
    _notesCtrl.dispose();
    for (final f in _fields) {
      f.dispose();
    }
    super.dispose();
  }

  MobileVault? get _selectedVault {
    for (final v in widget.vaults) {
      if (v.id == _vaultId) return v;
    }
    return widget.vaults.isNotEmpty ? widget.vaults.first : null;
  }

  Future<void> _pickVaultSheet() async {
    if (widget.vaults.isEmpty) return;
    final picked = await showModalBottomSheet<String>(
      context: context,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Choisir le coffre',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 10),
              for (final v in widget.vaults)
                Builder(
                  builder: (_) {
                    final meta = widget.vaultMeta[v.id];
                    final isSel = v.id == _vaultId;
                    return ListTile(
                      leading: VaultIcon(v.iconSlug, size: 36),
                      title: Text(v.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                      subtitle: Text(
                        (meta?.description.isNotEmpty ?? false)
                            ? meta!.description
                            : '${v.itemCount} élément(s)',
                      ),
                      trailing: isSel
                          ? Icon(Icons.check_rounded, color: Theme.of(ctx).colorScheme.primary)
                          : null,
                      onTap: () => Navigator.of(ctx).pop(v.id),
                    );
                  },
                ),
            ],
          ),
        ),
      ),
    );
    if (picked != null && mounted) {
      setState(() => _vaultId = picked);
    }
  }

  Future<void> _pickAutofillRuleSheet() async {
    final picked = await showModalBottomSheet<String>(
      context: context,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Remplissage automatique pour ce site',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 8),
              _autofillOptionTile(
                ctx,
                value: 'default',
                icon: Icons.public_rounded,
                title: 'Remplir sur tout ce domaine',
                subtitle: 'Proposé sur le site et ses sous-domaines (par défaut).',
              ),
              _autofillOptionTile(
                ctx,
                value: 'exact',
                icon: Icons.gps_fixed_rounded,
                title: 'Uniquement sur cet hôte exact',
                subtitle: 'Idéal pour un panneau d\'admin ou un sous-domaine dédié.',
              ),
              _autofillOptionTile(
                ctx,
                value: 'never',
                icon: Icons.block_rounded,
                title: 'Ne jamais remplir automatiquement',
                subtitle: 'Exclut cette fiche des suggestions AutoFill iOS.',
              ),
            ],
          ),
        ),
      ),
    );
    if (picked != null && mounted) {
      setState(() => _autofillRule = picked);
    }
  }

  Widget _autofillOptionTile(
    BuildContext ctx, {
    required String value,
    required IconData icon,
    required String title,
    required String subtitle,
  }) {
    final selected = _autofillRule == value;
    final scheme = Theme.of(ctx).colorScheme;
    return ListTile(
      leading: Icon(icon, color: selected ? scheme.primary : scheme.onSurfaceVariant),
      title: Text(title, style: const TextStyle(fontWeight: FontWeight.w600)),
      subtitle: Text(subtitle, style: const TextStyle(fontSize: 12.5)),
      trailing: selected ? Icon(Icons.check_rounded, color: scheme.primary) : null,
      onTap: () => Navigator.of(ctx).pop(value),
    );
  }

  Future<void> _scanTotpQr() async {
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        fullscreenDialog: true,
        builder: (_) => const QrScannerScreen(
          title: 'Scanner un QR code 2FA',
          stepOne: 'Visez le QR code d\'authentification affiché sur le site.',
          stepTwo: 'Ou choisissez une capture d\'écran ci-dessous.',
          allowImagePick: true,
        ),
      ),
    );
    if (scanned == null || scanned.trim().isEmpty || !mounted) return;
    try {
      final normalized = await validateTotpQr(raw: scanned.trim());
      if (!mounted) return;
      setState(() {
        _totpCtrl.text = normalized;
        _error = null;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Code 2FA scanné et prêt à être enregistré.'),
          duration: Duration(seconds: 2),
        ),
      );
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(err.toString()),
          duration: const Duration(seconds: 4),
        ),
      );
    }
  }

  List<MobileCustomField> _editorFields(List<MobileCustomField> fields) => _kind == 'card'
      ? withCardBillingFields(fields, WidgetsBinding.instance.platformDispatcher.locale.languageCode)
      : fields;

  void _changeKind(String nextKind) {
    if (nextKind == _kind) return;
    setState(() {
      _kind = nextKind;
      _obscurePassword = true;
      if (widget.existing == null) {
        for (final f in _fields) {
          f.dispose();
        }
        _fields.clear();
        for (final f in _editorFields(defaultFieldsForKind(nextKind))) {
          _fields.add(_EditableField(name: f.name, value: f.value, kind: f.kind, section: f.section));
        }
      }
    });
  }

  Future<void> _openPasswordGenerator() async {
    final generated = await showPasswordGeneratorSheet(context);
    if (generated != null && generated.isNotEmpty && mounted) {
      setState(() {
        _passwordCtrl.text = generated;
        _obscurePassword = false;
      });
    }
  }

  Future<void> _save() async {
    if (_titleCtrl.text.trim().isEmpty) {
      setState(() => _error = 'Donnez un titre à cet élément.');
      return;
    }
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      final tags = _tagsCtrl.text
          .split(',')
          .map((t) => t.trim())
          .where((t) => t.isNotEmpty)
          .toList();
      final urls = editedItemUrls(_urlCtrl.text, widget.existing?.urls ?? const []);
      final customFields = _fields
          .where((f) => !f.optional || f.valueCtrl.text.isNotEmpty)
          .where((f) => _kind != 'card' || !isCardBillingSection(f.section) || f.valueCtrl.text.trim().isNotEmpty)
          .map(
            (f) => MobileCustomField(
              name: f.nameCtrl.text.trim(),
              value: f.valueCtrl.text,
              kind: f.kind,
              section: f.section,
            ),
          )
          .toList();
      if (_ssoProvider.trim().isNotEmpty) {
        customFields.add(
          MobileCustomField(
            name: 'Se connecter avec',
            value: _ssoProvider.trim(),
            kind: 'sso_provider',
            section: '',
          ),
        );
      }
      if (_autofillRule == 'exact' || _autofillRule == 'never') {
        customFields.add(
          MobileCustomField(
            name: _urlCtrl.text.trim().isEmpty ? '*' : _urlCtrl.text.trim(),
            value: _autofillRule,
            kind: 'autofill_rule',
            section: '',
          ),
        );
      }
      final parsedRecovery = parseRecoveryCodes(_recoveryCodesCtrl.text)
          .map((e) => e.copyWith(used: _usedRecoveryCodes.contains(e.code)))
          .toList();
      if (parsedRecovery.isNotEmpty) {
        customFields.add(
          MobileCustomField(
            name: 'Codes de secours 2FA',
            value: serializeRecoveryCodes(parsedRecovery),
            kind: 'recovery_codes',
            section: 'Sécurité',
          ),
        );
      }

      final existing = widget.existing;
      final saveVaultId = existing?.vaultId ?? _vaultId;
      final draft = MobileItemDraft(
        id: existing?.id,
        kind: _kind,
        title: _titleCtrl.text.trim(),
        urls: urls,
        username: _usernameCtrl.text,
        password: _passwordCtrl.text,
        totpUri: _totpCtrl.text.trim().isEmpty ? null : _totpCtrl.text.trim(),
        notes: _notesCtrl.text,
        customFields: customFields,
        tags: tags,
        favorite: _favorite,
      );
      final savedId = await saveItem(vaultId: saveVaultId, draft: draft);
      if (existing != null && _vaultId != existing.vaultId) {
        await moveItemToVault(itemId: savedId, targetVaultId: _vaultId);
      }
      if (mounted) Navigator.of(context).pop(true);
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = err.toString());
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  String _fieldLabel(String en, String fr, String es, String it, String de, String pt) =>
      switch (WidgetsBinding.instance.platformDispatcher.locale.languageCode) {
        'fr' => fr, 'es' => es, 'it' => it, 'de' => de, 'pt' => pt, _ => en,
      };

  Widget _fieldEditor(_EditableField field) =>
      Row(
        key: ObjectKey(field),
        children: [
          Expanded(
            flex: 4,
            child: TextField(
              controller: field.nameCtrl,
              decoration: InputDecoration(labelText: _fieldLabel('Label', 'Libellé', 'Etiqueta', 'Etichetta', 'Bezeichnung', 'Etiqueta')),
            ),
          ),
          const SizedBox(width: 8),
          Expanded(
            flex: 6,
            child: TextField(
              controller: field.valueCtrl,
              keyboardType: switch (field.kind) {
                'email' => TextInputType.emailAddress,
                'url' => TextInputType.url,
                'phone' => TextInputType.phone,
                'date' => TextInputType.datetime,
                _ => null,
              },
              obscureText: field.isSecret && field.isObscured,
              autocorrect: !field.isSecret,
              enableSuggestions: !field.isSecret,
              decoration: InputDecoration(
                labelText: field.isSecret
                    ? _fieldLabel('Hidden value', 'Valeur secrète', 'Valor oculto', 'Valore nascosto', 'Verborgener Wert', 'Valor oculto')
                    : _fieldLabel('Value', 'Valeur', 'Valor', 'Valore', 'Wert', 'Valor'),
                suffixIcon: field.isSecret
                    ? IconButton(
                        icon: Icon(
                          field.isObscured ? Icons.visibility_outlined : Icons.visibility_off_outlined,
                        ),
                        tooltip: field.isObscured
                            ? _fieldLabel('Show', 'Afficher', 'Mostrar', 'Mostra', 'Anzeigen', 'Mostrar')
                            : _fieldLabel('Hide', 'Masquer', 'Ocultar', 'Nascondi', 'Ausblenden', 'Ocultar'),
                        onPressed: () => setState(() => field.isObscured = !field.isObscured),
                      )
                    : null,
              ),
            ),
          ),
          IconButton(
            icon: const Icon(Icons.remove_circle_outline, size: 20),
            onPressed: () {
              setState(() {
                field.dispose();
                _fields.remove(field);
              });
            },
          ),
        ],
      );

  List<Widget> _positionedEditors(ItemFieldSlot slot) => [
    for (final field in _fields)
      if (field.slot == slot) ...[_fieldEditor(field), const SizedBox(height: 10)],
  ];

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final showLoginCore = _kind == 'login';
    final bank = isBankAccount(_kind, _fields.map((field) => field.nameCtrl.text));
    final selectedVault = _selectedVault;
    final pwStrength = evaluatePasswordStrength(_passwordCtrl.text);
    final editorTitle = widget.existing != null
        ? 'Modifier'
        : (widget.initialTemplate?.label ?? 'Nouvel élément');

    return Scaffold(
      appBar: AppBar(
        title: Text(editorTitle),
        actions: [
          TextButton(
            onPressed: _saving ? null : _save,
            child: _saving
                ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                : const Text('Enregistrer', style: TextStyle(fontWeight: FontWeight.w700)),
          ),
        ],
      ),
      body: ListView(
        controller: _scroll,
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
        children: [
          // Top Account + Vault selector pill
          if (selectedVault != null) ...[
            InkWell(
              borderRadius: BorderRadius.circular(14),
              onTap: widget.vaults.length > 1 ? _pickVaultSheet : null,
              child: Container(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                decoration: BoxDecoration(
                  color: isDark ? const Color(0xFF1C1E24) : scheme.surfaceContainerHighest.withValues(alpha: 0.6),
                  borderRadius: BorderRadius.circular(14),
                ),
                child: Row(
                  children: [
                    if (widget.activeAccount != null) ...[
                      CircleAvatar(
                        radius: 12,
                        backgroundColor: accountColorFromKey(widget.activeAccount!.color),
                        child: Text(
                          widget.activeAccount!.name.isNotEmpty
                              ? widget.activeAccount!.name.substring(0, 1).toUpperCase()
                              : 'L',
                          style: const TextStyle(color: Colors.white, fontSize: 11, fontWeight: FontWeight.w700),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Flexible(
                        child: Text(
                          widget.activeAccount!.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w600,
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      ),
                      Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 8),
                        child: Text('·', style: TextStyle(color: scheme.onSurfaceVariant)),
                      ),
                    ],
                    VaultIcon(selectedVault.iconSlug, size: 19),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text(
                        selectedVault.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w700),
                      ),
                    ),
                    if (widget.vaults.length > 1)
                      Icon(Icons.unfold_more_rounded, size: 18, color: scheme.onSurfaceVariant),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
          ],
          if (widget.existing == null && widget.initialTemplate == null) ...[
            SizedBox(
              height: 44,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: kCategories.length,
                separatorBuilder: (_, _) => const SizedBox(width: 8),
                itemBuilder: (_, idx) {
                  final cat = kCategories[idx];
                  final selected = cat.id == _kind;
                  return ChoiceChip(
                    avatar: Image.asset(cat.artAsset, width: 18, height: 18, excludeFromSemantics: true),
                    label: Text(cat.label),
                    selected: selected,
                    onSelected: (_) => _changeKind(cat.id),
                  );
                },
              ),
            ),
            const SizedBox(height: 14),
          ],
          TextField(
            controller: _titleCtrl,
            decoration: const InputDecoration(labelText: 'Titre'),
            textCapitalization: TextCapitalization.sentences,
          ),
          const SizedBox(height: 12),
          ..._positionedEditors(ItemFieldSlot.email),
          if (showLoginCore || bank) ...[
            TextField(
              controller: _usernameCtrl,
              decoration: InputDecoration(labelText: bank ? bankCustomerIdLabel : 'Identifiant / E-mail'),
              keyboardType: bank ? TextInputType.number : TextInputType.text,
              enableSuggestions: false,
              autocorrect: false,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _passwordCtrl,
              obscureText: _obscurePassword,
              keyboardType: bank ? TextInputType.number : TextInputType.visiblePassword,
              autocorrect: false,
              enableSuggestions: false,
              decoration: InputDecoration(
                labelText: bank ? bankAccessCodeLabel : 'Mot de passe',
                suffixIcon: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (!bank)
                      IconButton(
                        icon: const Icon(Icons.auto_awesome_rounded, size: 20),
                        tooltip: 'Générateur de mot de passe',
                        onPressed: _openPasswordGenerator,
                      ),
                    IconButton(
                      icon: Icon(_obscurePassword ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                      onPressed: () => setState(() => _obscurePassword = !_obscurePassword),
                    ),
                  ],
                ),
              ),
            ),
            if (bank) const SizedBox(height: 12),
          ],
          if (showLoginCore) ...[
            if (pwStrength.score > 0) ...[
              const SizedBox(height: 6),
              Row(
                children: [
                  Expanded(
                    child: ClipRRect(
                      borderRadius: BorderRadius.circular(999),
                      child: LinearProgressIndicator(
                        value: pwStrength.progress,
                        minHeight: 4,
                        backgroundColor: scheme.outlineVariant.withValues(alpha: 0.35),
                        valueColor: AlwaysStoppedAnimation<Color>(pwStrength.color),
                      ),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Text(
                    pwStrength.label,
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: pwStrength.color,
                    ),
                  ),
                ],
              ),
            ],
            const SizedBox(height: 12),
            TextField(
              controller: _urlCtrl,
              decoration: InputDecoration(
                labelText: 'Site web (URL)',
                helperText: _autofillRule == 'exact'
                    ? 'Remplissage auto : hôte exact uniquement'
                    : _autofillRule == 'never'
                        ? 'Remplissage auto : désactivé pour ce site'
                        : null,
                suffixIcon: IconButton(
                  tooltip: 'Règle de remplissage automatique',
                  icon: Icon(
                    _autofillRule == 'never'
                        ? Icons.block_rounded
                        : _autofillRule == 'exact'
                            ? Icons.gps_fixed_rounded
                            : Icons.tune_rounded,
                    color: _autofillRule == 'default' ? null : scheme.primary,
                    size: 20,
                  ),
                  onPressed: _pickAutofillRuleSheet,
                ),
              ),
              keyboardType: TextInputType.url,
              autocorrect: false,
            ),
            const SizedBox(height: 14),
          ],
          ..._positionedEditors(ItemFieldSlot.website),
          if (showLoginCore) ...[
            // "Se connecter avec" (SSO provider) selector
            Text(
              'Se connecter avec (optionnel)',
              style: TextStyle(
                fontSize: 12.5,
                fontWeight: FontWeight.w600,
                color: scheme.onSurfaceVariant,
              ),
            ),
            const SizedBox(height: 6),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final sso in kSsoProviders)
                    Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: ChoiceChip(
                        avatar: Icon(sso.icon, size: 16, color: sso.color),
                        label: Text(sso.label, style: const TextStyle(fontSize: 12.5)),
                        selected: _ssoProvider.toLowerCase() == sso.id.toLowerCase(),
                        visualDensity: VisualDensity.compact,
                        onSelected: (sel) => setState(() => _ssoProvider = sel ? sso.id : ''),
                      ),
                    ),
                ],
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _totpCtrl,
              decoration: InputDecoration(
                labelText: 'URI 2FA (otpauth://… ou clé Base32)',
                suffixIcon: IconButton(
                  tooltip: 'Scanner un QR code 2FA',
                  icon: const Icon(Icons.qr_code_scanner_rounded),
                  onPressed: _scanTotpQr,
                ),
              ),
              autocorrect: false,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _recoveryCodesCtrl,
              minLines: 3,
              maxLines: 6,
              autocorrect: false,
              style: const TextStyle(fontFamily: 'Menlo', fontSize: 13),
              decoration: const InputDecoration(
                labelText: 'Codes de secours 2FA (un par ligne ou collés en bloc)',
                alignLabelWithHint: true,
              ),
            ),
            const SizedBox(height: 12),
          ],
          for (final field in _fields)
            if (field.slot == ItemFieldSlot.other && field.section.trim().isEmpty) ...[
              _fieldEditor(field),
              const SizedBox(height: 10),
            ],
          Align(
            alignment: Alignment.centerLeft,
            child: MenuAnchor(
              menuChildren: [
                for (final choice in addableFieldChoices)
                  MenuItemButton(
                    onPressed: () => setState(() {
                      _fields.add(_EditableField(name: choice.name, value: '', kind: choice.kind, section: '', optional: true));
                      if (choice.kind == 'email' || choice.kind == 'url') _scroll.jumpTo(0);
                    }),
                    child: Text(choice.label),
                  ),
              ],
              builder: (context, controller, _) => TextButton.icon(
                onPressed: () => controller.isOpen ? controller.close() : controller.open(),
                icon: const Icon(Icons.add_rounded),
                label: Text(_fieldLabel('Add field', 'Ajouter un champ', 'Añadir campo', 'Aggiungi campo', 'Feld hinzufügen', 'Adicionar campo')),
              ),
            ),
          ),
          for (var i = 0; i < _fields.length; i++) if (_fields[i].slot == ItemFieldSlot.other && _fields[i].section.trim().isNotEmpty) ...[
            if (_kind == 'card' && isCardBillingSection(_fields[i].section) &&
                (i == 0 || _fields[i - 1].section != _fields[i].section))
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 12),
                child: Text(_fields[i].section, style: Theme.of(context).textTheme.titleMedium),
              ),
            if (_kind == 'card' && _fields[i].kind == 'text' &&
                isCardBillingSection(_fields[i].section) && isCardBillingLabel(_fields[i].nameCtrl.text))
              TextField(
                controller: _fields[i].valueCtrl,
                decoration: InputDecoration(labelText: _fields[i].nameCtrl.text),
              )
            else
              _fieldEditor(_fields[i]),
            const SizedBox(height: 10),
          ],
          const SizedBox(height: 8),
          TextField(
            controller: _tagsCtrl,
            decoration: const InputDecoration(labelText: 'Tags (séparés par des virgules)'),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _notesCtrl,
            minLines: 3,
            maxLines: 6,
            decoration: const InputDecoration(labelText: 'Remarques'),
          ),
          const SizedBox(height: 8),
          SwitchListTile.adaptive(
            contentPadding: EdgeInsets.zero,
            title: const Text('Marquer comme favori'),
            value: _favorite,
            onChanged: (val) => setState(() => _favorite = val),
          ),
          if (_error != null) ...[
            const SizedBox(height: 8),
            Text(_error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
          ],
        ],
      ),
    );
  }
}
