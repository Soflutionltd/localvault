import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/recovery_codes.dart';

class ItemEditorScreen extends StatefulWidget {
  final List<MobileVault> vaults;
  final String initialVaultId;
  final MobileItemDetail? existing;

  const ItemEditorScreen({
    super.key,
    required this.vaults,
    required this.initialVaultId,
    this.existing,
  });

  @override
  State<ItemEditorScreen> createState() => _ItemEditorScreenState();
}

class _EditableField {
  final TextEditingController nameCtrl;
  final TextEditingController valueCtrl;
  String kind;
  String section;

  _EditableField({
    required String name,
    required String value,
    required this.kind,
    required this.section,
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
  final List<_EditableField> _fields = [];
  bool _saving = false;
  bool _obscurePassword = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    final ex = widget.existing;
    _kind = ex?.kind ?? 'login';
    _vaultId = ex?.vaultId ?? widget.initialVaultId;
    _favorite = ex?.favorite ?? false;
    _titleCtrl = TextEditingController(text: ex?.title ?? '');
    _usernameCtrl = TextEditingController(text: ex?.username ?? '');
    _passwordCtrl = TextEditingController(text: ex?.password ?? '');
    _urlCtrl = TextEditingController(text: ex != null && ex.urls.isNotEmpty ? ex.urls.first : '');
    _totpCtrl = TextEditingController(text: ex?.totpUri ?? '');
    _tagsCtrl = TextEditingController(text: ex?.tags.join(', ') ?? '');
    _notesCtrl = TextEditingController(text: ex?.notes ?? '');

    final initialFields = ex?.customFields ?? defaultFieldsForKind(_kind);
    final initialRecovery = <RecoveryCodeEntry>[];
    for (final f in initialFields) {
      if (f.kind == 'recovery_codes') {
        final parsed = parseRecoveryCodes(f.value);
        initialRecovery.addAll(parsed);
        for (final entry in parsed) {
          if (entry.used) _usedRecoveryCodes.add(entry.code);
        }
        continue;
      }
      _fields.add(_EditableField(name: f.name, value: f.value, kind: f.kind, section: f.section));
    }
    _recoveryCodesCtrl = TextEditingController(
      text: initialRecovery.map((e) => e.code).join('\n'),
    );
  }

  @override
  void dispose() {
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

  void _changeKind(String nextKind) {
    if (nextKind == _kind) return;
    setState(() {
      _kind = nextKind;
      if (widget.existing == null) {
        for (final f in _fields) {
          f.dispose();
        }
        _fields.clear();
        for (final f in defaultFieldsForKind(nextKind)) {
          _fields.add(_EditableField(name: f.name, value: f.value, kind: f.kind, section: f.section));
        }
      }
    });
  }

  Future<void> _generateInlinePassword() async {
    try {
      final pw = await generatePassword(length: BigInt.from(20), digits: true, symbols: true);
      if (!mounted) return;
      setState(() {
        _passwordCtrl.text = pw;
        _obscurePassword = false;
      });
    } catch (_) {}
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
      final urls = _urlCtrl.text.trim().isEmpty ? <String>[] : <String>[_urlCtrl.text.trim()];
      final customFields = _fields
          .map(
            (f) => MobileCustomField(
              name: f.nameCtrl.text.trim(),
              value: f.valueCtrl.text,
              kind: f.kind,
              section: f.section,
            ),
          )
          .toList();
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
      final draft = MobileItemDraft(
        id: widget.existing?.id,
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
      await saveItem(vaultId: _vaultId, draft: draft);
      if (mounted) Navigator.of(context).pop(true);
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = err.toString());
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final showLoginCore = _kind == 'login';
    return Scaffold(
      appBar: AppBar(
        title: Text(widget.existing == null ? 'Nouvel élément' : 'Modifier'),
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
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
        children: [
          if (widget.existing == null) ...[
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
                    avatar: Icon(cat.icon, size: 16, color: selected ? null : cat.color),
                    label: Text(cat.label),
                    selected: selected,
                    onSelected: (_) => _changeKind(cat.id),
                  );
                },
              ),
            ),
            const SizedBox(height: 14),
          ],
          if (widget.vaults.isNotEmpty) ...[
            DropdownButtonFormField<String>(
              initialValue: widget.vaults.any((v) => v.id == _vaultId) ? _vaultId : widget.vaults.first.id,
              decoration: const InputDecoration(labelText: 'Coffre'),
              items: widget.vaults
                  .map((v) => DropdownMenuItem(value: v.id, child: Text(v.name)))
                  .toList(),
              onChanged: widget.existing == null
                  ? (val) {
                      if (val != null) setState(() => _vaultId = val);
                    }
                  : null,
            ),
            const SizedBox(height: 12),
          ],
          TextField(
            controller: _titleCtrl,
            decoration: const InputDecoration(labelText: 'Titre'),
            textCapitalization: TextCapitalization.sentences,
          ),
          const SizedBox(height: 12),
          if (showLoginCore) ...[
            TextField(
              controller: _usernameCtrl,
              decoration: const InputDecoration(labelText: 'Identifiant / E-mail'),
              keyboardType: TextInputType.emailAddress,
              autocorrect: false,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _passwordCtrl,
              obscureText: _obscurePassword,
              decoration: InputDecoration(
                labelText: 'Mot de passe',
                suffixIcon: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    IconButton(
                      icon: const Icon(Icons.auto_awesome_rounded, size: 20),
                      tooltip: 'Générer',
                      onPressed: _generateInlinePassword,
                    ),
                    IconButton(
                      icon: Icon(_obscurePassword ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                      onPressed: () => setState(() => _obscurePassword = !_obscurePassword),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _urlCtrl,
              decoration: const InputDecoration(labelText: 'Site web (URL)'),
              keyboardType: TextInputType.url,
              autocorrect: false,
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
          for (var i = 0; i < _fields.length; i++) ...[
            Row(
              children: [
                Expanded(
                  flex: 4,
                  child: TextField(
                    controller: _fields[i].nameCtrl,
                    decoration: const InputDecoration(labelText: 'Libellé'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  flex: 6,
                  child: TextField(
                    controller: _fields[i].valueCtrl,
                    decoration: InputDecoration(
                      labelText: _fields[i].kind == 'password' ? 'Valeur secrète' : 'Valeur',
                    ),
                  ),
                ),
                IconButton(
                  icon: const Icon(Icons.remove_circle_outline, size: 20),
                  onPressed: () {
                    setState(() {
                      _fields[i].dispose();
                      _fields.removeAt(i);
                    });
                  },
                ),
              ],
            ),
            const SizedBox(height: 10),
          ],
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton.icon(
              onPressed: () => setState(() {
                _fields.add(_EditableField(name: '', value: '', kind: 'text', section: ''));
              }),
              icon: const Icon(Icons.add_rounded),
              label: const Text('Ajouter un champ'),
            ),
          ),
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
