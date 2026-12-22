import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart' show MobileItemSummary;
import 'package:mobile/utils/item_search.dart';
import 'package:mobile/utils/password_tools.dart';
import 'package:mobile/widgets/vault_item_tile.dart';

String _text(String english, String french) =>
    WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr' ? french : english;

String get _notice => _text(
  'Use fictional data only. Changes disappear when you leave the demo.',
  'Utilisez des données fictives. Les modifications disparaissent à la sortie de la démo.',
);

// The route owns the entire session. No vault path, account, persistent store or device services.
class DemoVaultScreen extends StatefulWidget {
  const DemoVaultScreen({super.key});

  @override
  State<DemoVaultScreen> createState() => _DemoVaultScreenState();
}

class _DemoItem {
  final String id;
  final String kind;
  final String title;
  final String subtitle;
  final String? password;
  final Map<String, String> details;
  final bool favorite;

  _DemoItem(
    this.id,
    this.kind,
    this.title,
    this.subtitle, {
    this.password,
    this.details = const {},
    this.favorite = false,
  });

  MobileItemSummary get summary => MobileItemSummary(
    id: id,
    vaultId: 'demo',
    kind: kind,
    title: title,
    username: subtitle,
    urls: const [],
    tags: const [],
    favorite: favorite,
    archived: false,
    deleted: false,
    hasPassword: password != null,
    hasTotp: false,
    hasPasskey: false,
    updatedMs: BigInt.zero,
    subtitle: subtitle,
    cardNetwork: kind == 'card' ? 'visa' : '',
  );
}

class _DemoVaultScreenState extends State<DemoVaultScreen> {
  final _search = TextEditingController();
  bool _favorites = false;
  int _nextID = 0;
  late final _items = [
    _DemoItem(
      'mail',
      'login',
      'Nova Mail',
      'alex@example.org',
      password: generateMemorablePassword(),
      favorite: true,
      details: {_text('Website', 'Site web'): 'https://mail.example.org'},
    ),
    _DemoItem(
      'cloud',
      'login',
      'Cloud Drive',
      'alex.rivers@example.org',
      password: generateMemorablePassword(),
      details: {_text('Website', 'Site web'): 'https://drive.example.org'},
    ),
    _DemoItem(
      'card',
      'card',
      _text('Travel card', 'Carte de voyage'),
      'Visa •••• 0000',
      details: {_text('Cardholder', 'Titulaire'): 'Alex Rivers', _text('Expires', 'Expiration'): '12/30'},
    ),
    _DemoItem(
      'identity',
      'identity',
      'Alex Rivers',
      'alex@example.org',
      details: {
        _text('First name', 'Prénom'): 'Alex',
        _text('Last name', 'Nom'): 'Rivers',
        _text('City', 'Ville'): 'Lyon',
        _text('Country', 'Pays'): 'France',
      },
    ),
  ];

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<void> _open([_DemoItem? item]) async {
    final id = item?.id ?? 'sample-${_nextID++}';
    final updated = await Navigator.of(context).push<_DemoItem>(
      MaterialPageRoute(
        builder: (_) => _DemoDetail(item: item, id: id),
      ),
    );
    if (!mounted || updated == null) return;
    setState(() {
      if (item == null) {
        _search.clear();
        _favorites = false;
        _items.insert(0, updated);
      } else {
        _items[_items.indexOf(item)] = updated;
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final items = _items.where((item) => !_favorites || item.favorite).map((item) => item.summary).toList();
    final visible = _search.text.trim().isEmpty ? items : rankItemsForSearch(items, _search.text);
    return Scaffold(
      appBar: AppBar(
        leading: IconButton(
          tooltip: _text('Exit demo', 'Quitter la démo'),
          icon: const Icon(Icons.close_rounded),
          onPressed: () => Navigator.pop(context),
        ),
        title: Text(_text('Demo vault', 'Coffre de démo')),
        actions: [
          IconButton(
            onPressed: () => _open(),
            icon: const Icon(Icons.add_rounded),
            tooltip: _text('Add a login', 'Ajouter un identifiant'),
          ),
        ],
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Text(_notice, style: Theme.of(context).textTheme.bodyMedium),
            const SizedBox(height: 16),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _search,
                    autofillHints: null,
                    autocorrect: false,
                    enableSuggestions: false,
                    onChanged: (_) => setState(() {}),
                    decoration: InputDecoration(
                      prefixIcon: const Icon(Icons.search_rounded),
                      hintText: _text('Search the demo vault', 'Rechercher dans la démo'),
                      suffixIcon: _search.text.isEmpty
                          ? null
                          : IconButton(
                              icon: const Icon(Icons.close),
                              tooltip: _text('Clear', 'Effacer'),
                              onPressed: () => setState(_search.clear),
                            ),
                    ),
                  ),
                ),
                IconButton(
                  isSelected: _favorites,
                  tooltip: _text('Favorites only', 'Favoris uniquement'),
                  icon: const Icon(Icons.star_outline_rounded),
                  selectedIcon: const Icon(Icons.star_rounded),
                  onPressed: () => setState(() => _favorites = !_favorites),
                ),
              ],
            ),
            const SizedBox(height: 14),
            if (visible.isEmpty) Text(_text('No matching items.', 'Aucune fiche correspondante.')),
            for (final item in visible)
              Card(
                clipBehavior: Clip.antiAlias,
                child: VaultItemTile(
                  item: item,
                  showWebsiteIcons: false,
                  onTap: () => _open(_items.firstWhere((entry) => entry.id == item.id)),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _DemoDetail extends StatefulWidget {
  final _DemoItem? item;
  final String id;
  const _DemoDetail({required this.item, required this.id});

  @override
  State<_DemoDetail> createState() => _DemoDetailState();
}

class _DemoDetailState extends State<_DemoDetail> {
  final _form = GlobalKey<FormState>();
  late final _title = TextEditingController(text: widget.item?.title);
  late final _username = TextEditingController(text: widget.item?.subtitle);
  late final _password = TextEditingController(text: widget.item?.password);
  late bool _favorite = widget.item?.favorite ?? false;
  bool _visible = false;

  @override
  void dispose() {
    _title.dispose();
    _username.dispose();
    _password.dispose();
    super.dispose();
  }

  void _save() {
    if (!_form.currentState!.validate()) return;
    final item = widget.item;
    Navigator.pop(
      context,
      _DemoItem(
        widget.id,
        item?.kind ?? 'login',
        _title.text.trim(),
        _username.text.trim(),
        password: item == null || item.kind == 'login' ? _password.text : null,
        details: item?.details ?? const {},
        favorite: _favorite,
      ),
    );
  }

  Widget _field(String label, TextEditingController controller, {bool secret = false}) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 16),
      child: TextFormField(
        controller: controller,
        obscureText: secret && !_visible,
        autofillHints: null,
        autocorrect: false,
        enableSuggestions: false,
        enableIMEPersonalizedLearning: false,
        validator: (value) => value == null || value.trim().isEmpty ? _text('Required', 'Obligatoire') : null,
        decoration: InputDecoration(
          labelText: label,
          suffixIcon: secret
              ? IconButton(
                  tooltip: _visible
                      ? _text('Hide password', 'Masquer le mot de passe')
                      : _text('Show password', 'Afficher le mot de passe'),
                  onPressed: () => setState(() => _visible = !_visible),
                  icon: Icon(_visible ? Icons.visibility_off_outlined : Icons.visibility_outlined),
                )
              : null,
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    return Scaffold(
      appBar: AppBar(
        title: Text(_text('Demo vault', 'Coffre de démo')),
        actions: [
          IconButton(
            tooltip: _text('Favorite', 'Favori'),
            isSelected: _favorite,
            icon: const Icon(Icons.star_outline_rounded),
            selectedIcon: const Icon(Icons.star_rounded),
            onPressed: () => setState(() => _favorite = !_favorite),
          ),
        ],
      ),
      body: SafeArea(
        child: Form(
          key: _form,
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Text(_notice),
              const SizedBox(height: 20),
              if (item == null || item.kind == 'login') ...[
                _field(_text('Title', 'Titre'), _title),
                _field(_text('Username', 'Identifiant'), _username),
                _field(_text('Password', 'Mot de passe'), _password, secret: true),
                OutlinedButton.icon(
                  icon: const Icon(Icons.refresh_rounded),
                  label: Text(_text('Generate password', 'Générer un mot de passe')),
                  onPressed: () => setState(() {
                    _password.text = generateMemorablePassword();
                    _visible = true;
                  }),
                ),
              ] else
                ListTile(title: Text(item.title), subtitle: Text(item.subtitle)),
              if (item != null)
                for (final field in item.details.entries)
                  ListTile(title: Text(field.key), subtitle: Text(field.value)),
              const SizedBox(height: 18),
              FilledButton(onPressed: _save, child: Text(_text('Save in demo', 'Enregistrer dans la démo'))),
            ],
          ),
        ),
      ),
    );
  }
}
