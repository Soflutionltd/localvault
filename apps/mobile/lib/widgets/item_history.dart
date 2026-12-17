import 'dart:convert';

import 'activity_labels.dart';

import 'package:material_ui/material_ui.dart';

const _languages = ['en', 'fr', 'es', 'it', 'de', 'pt'];
const _messages = <String, List<String>>{
  'date_unknown': [
    'Unknown date',
    'Date inconnue',
    'Fecha desconocida',
    'Data sconosciuta',
    'Datum unbekannt',
    'Data desconhecida',
  ],
  'created': [
    "Created",
    "Création",
    "Creación",
    "Creazione",
    "Erstellt",
    "Criação",
  ],
  'edited': [
    "Edited",
    "Modification",
    "Modificación",
    "Modifica",
    "Bearbeitet",
    "Alteração",
  ],
  'password_changed': [
    "Password changed",
    "Mot de passe modifié",
    "Contraseña cambiada",
    "Password modificata",
    "Passwort geändert",
    "Palavra-passe alterada",
  ],
  'passkey_added': [
    "Passkey added",
    "Clé d’accès ajoutée",
    "Clave de acceso añadida",
    "Passkey aggiunta",
    "Passkey hinzugefügt",
    "Chave de acesso adicionada",
  ],
  'passkey_removed': [
    "Passkey removed",
    "Clé d’accès retirée",
    "Clave de acceso retirada",
    "Passkey rimossa",
    "Passkey entfernt",
    "Chave de acesso removida",
  ],
  'passkey_used': [
    "Passkey used",
    "Clé d’accès utilisée",
    "Clave de acceso utilizada",
    "Passkey usata",
    "Passkey verwendet",
    "Chave de acesso utilizada",
  ],
  'attachment_added': [
    "Attachment added",
    "Pièce jointe ajoutée",
    "Archivo adjunto añadido",
    "Allegato aggiunto",
    "Anhang hinzugefügt",
    "Anexo adicionado",
  ],
  'attachment_removed': [
    "Attachment removed",
    "Pièce jointe retirée",
    "Archivo adjunto eliminado",
    "Allegato rimosso",
    "Anhang entfernt",
    "Anexo removido",
  ],
  'favorited': [
    "Added to favorites",
    "Ajout aux favoris",
    "Añadido a favoritos",
    "Aggiunto ai preferiti",
    "Zu Favoriten hinzugefügt",
    "Adicionado aos favoritos",
  ],
  'unfavorited': [
    "Removed from favorites",
    "Retrait des favoris",
    "Eliminado de favoritos",
    "Rimosso dai preferiti",
    "Aus Favoriten entfernt",
    "Removido dos favoritos",
  ],
  'archived': [
    "Archived",
    "Archivé",
    "Archivado",
    "Archiviato",
    "Archiviert",
    "Arquivado",
  ],
  'unarchived': [
    "Unarchived",
    "Désarchivage",
    "Desarchivado",
    "Rimosso dall’archivio",
    "Aus Archiv entfernt",
    "Desarquivado",
  ],
  'deleted': [
    "Moved to trash",
    "Mise à la corbeille",
    "Movido a la papelera",
    "Spostato nel cestino",
    "In den Papierkorb verschoben",
    "Movido para o lixo",
  ],
  'restored': [
    "Restored",
    "Restauration",
    "Restaurado",
    "Ripristino",
    "Wiederhergestellt",
    "Restaurado",
  ],
  'rekeyed': [
    "Encryption key renewed",
    "Clé de chiffrement renouvelée",
    "Clave de cifrado renovada",
    "Chiave di cifratura rinnovata",
    "Schlüssel erneuert",
    "Chave de encriptação renovada",
  ],
  'unknown': [
    "Saved version",
    "Version enregistrée",
    "Versión guardada",
    "Versione salvata",
    "Gespeicherte Version",
    "Versão guardada",
  ],
  'first': [
    "First known version",
    "Première version connue",
    "Primera versión conocida",
    "Prima versione nota",
    "Erste bekannte Version",
    "Primeira versão conhecida",
  ],
  'last': [
    "Last change",
    "Dernière modification",
    "Última modificación",
    "Ultima modifica",
    "Letzte Änderung",
    "Última alteração",
  ],
  'desktop': [
    "Desktop app",
    "Application de bureau",
    "Aplicación de escritorio",
    "App desktop",
    "Desktop-App",
    "Aplicação de computador",
  ],
  'mobile': [
    "Mobile app",
    "Application mobile",
    "Aplicación móvil",
    "App mobile",
    "Mobile App",
    "Aplicação móvel",
  ],
  'browser': [
    "Browser extension",
    "Extension navigateur",
    "Extensión del navegador",
    "Estensione del browser",
    "Browser-Erweiterung",
    "Extensão do navegador",
  ],
  'agent': [
    "MCP agent",
    "Agent MCP",
    "Agente MCP",
    "Agente MCP",
    "MCP-Agent",
    "Agente MCP",
  ],
  'cli': [
    "Command line",
    "Ligne de commande",
    "Línea de comandos",
    "Riga di comando",
    "Befehlszeile",
    "Linha de comandos",
  ],
  'import': [
    "Data import",
    "Import de données",
    "Importación de datos",
    "Importazione dati",
    "Datenimport",
    "Importação de dados",
  ],
  'system': ["System", "Système", "Sistema", "Sistema", "System", "Sistema"],
  'unknown_source': [
    "Unknown source",
    "Origine inconnue",
    "Origen desconocido",
    "Origine sconosciuta",
    "Unbekannte Quelle",
    "Origem desconhecida",
  ],
  'own': [
    "Your account",
    "Votre compte",
    "Tu cuenta",
    "Il tuo account",
    "Ihr Konto",
    "A sua conta",
  ],
  'other': [
    "Unknown author",
    "Auteur inconnu",
    "Autor desconocido",
    "Autore sconosciuto",
    "Autor unbekannt",
    "Autor desconhecido",
  ],
  'show': [
    "View history",
    "Voir l’historique",
    "Ver historial",
    "Mostra cronologia",
    "Verlauf anzeigen",
    "Ver histórico",
  ],
  'hide': [
    "Hide history",
    "Masquer l’historique",
    "Ocultar historial",
    "Nascondi cronologia",
    "Verlauf ausblenden",
    "Ocultar histórico",
  ],
  'unavailable': [
    "History unavailable",
    "Historique indisponible",
    "Historial no disponible",
    "Cronologia non disponibile",
    "Verlauf nicht verfügbar",
    "Histórico indisponível",
  ],
};

class ItemHistory extends StatefulWidget {
  const ItemHistory({super.key, required this.historyJson, this.usageJson});
  final String? usageJson;
  final String? historyJson;

  @override
  State<ItemHistory> createState() => _ItemHistoryState();
}

class _ItemHistoryState extends State<ItemHistory> {
  bool expanded = false;
  late List<Map<String, dynamic>> events = _decode();

  List<Map<String, dynamic>> _decode() {
    final raw = widget.historyJson;
    if (raw == null) return const [];
    return (jsonDecode(raw) as List).cast<Map<String, dynamic>>();
  }

  @override
  void didUpdateWidget(ItemHistory oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.historyJson != oldWidget.historyJson) {
      events = _decode();
      expanded = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    final language =
        WidgetsBinding.instance.platformDispatcher.locale.languageCode;
    final index = _languages.indexOf(language);
    String label(String key) =>
        (_messages[key] ?? _messages['unknown']!)[index < 0 ? 0 : index];
    final theme = Theme.of(context);
    final usage = (jsonDecode(widget.usageJson ?? '[]') as List).cast<List>();
    if (events.isEmpty && usage.isEmpty) {
      return Text(label('unavailable'), style: theme.textTheme.bodySmall);
    }
    String timestamp(Object? value) {
      if (value is! int || value < 0 || value > 8640000000000000) {
        return label('date_unknown');
      }
      final time = DateTime.fromMillisecondsSinceEpoch(value);
      String two(int number) => number.toString().padLeft(2, '0');
      final date = language == 'en'
          ? '${time.year}-${two(time.month)}-${two(time.day)}'
          : '${two(time.day)}/${two(time.month)}/${time.year}';
      return '$date · ${two(time.hour)}:${two(time.minute)}:${two(time.second)}';
    }

    Widget row(Map<String, dynamic> event, String title) {
      final stamp = timestamp(event['timestamp_ms']);
      final account = event['own_account'] == true
          ? label('own')
          : event['member'] as String? ?? label('other');
      final origin = event['origin'] as String;
      const platforms = {
        'mac': 'macOS',
        'linux': 'Linux',
        'windows': 'Windows',
        'ios': 'iOS',
        'android': 'Android',
      };
      final platform = platforms[event['platform']];
      final source = label(origin == 'unknown' ? 'unknown_source' : origin);
      return Padding(
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: 12,
              runSpacing: 4,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text(title, style: theme.textTheme.titleSmall),
                Text(stamp, style: theme.textTheme.bodySmall),
              ],
            ),
            const SizedBox(height: 3),
            Row(
              children: [
                Icon(
                  switch (origin) {
                    'agent' => Icons.smart_toy_outlined,
                    'browser' => Icons.language,
                    'mobile' => Icons.smartphone,
                    'desktop' => Icons.computer,
                    'import' => Icons.file_download_outlined,
                    'cli' => Icons.code,
                    'system' => Icons.settings_outlined,
                    _ => Icons.history,
                  },
                  size: 15,
                  color: theme.colorScheme.primary,
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    [account, source, ?platform].join(' · '),
                    style: theme.textTheme.bodySmall,
                  ),
                ),
              ],
            ),
          ],
        ),
      );
    }

    Widget usageRow(List entry) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 6),
      child: Text(
        [
          timestamp(entry.first),
          activityName(
            entry[1] as String,
            entry.length > 2 ? entry[2] as String : '',
          ),
        ].join(' · '),
        style: theme.textTheme.bodySmall,
      ),
    );
    final latest = events.firstOrNull;
    return Card(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!expanded && usage.isNotEmpty) ...[
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 10, 14, 0),
              child: Text(
                activityText('Last use on this device'),
                style: theme.textTheme.titleSmall,
              ),
            ),
            usageRow(usage.first),
          ] else if (!expanded && latest != null)
            row(
              events.last,
              label(events.last['action'] == 'created' ? 'created' : 'first'),
            ),
          TextButton(
            onPressed: () => setState(() => expanded = !expanded),
            child: Text(label(expanded ? 'hide' : 'show')),
          ),
          if (expanded)
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 280),
              child: ListView.builder(
                shrinkWrap: true,
                primary: false,
                itemCount: events.length + usage.length,
                itemBuilder: (context, index) {
                  if (index < events.length) {
                    final event = events[index];
                    return row(event, label(event['action'] as String));
                  }
                  return usageRow(usage[index - events.length]);
                },
              ),
            ),
        ],
      ),
    );
  }
}
