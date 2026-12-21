# Architecture de Drivich

Drivich s'inspire de la **philosophie** d'Immich (services séparés, métadonnées en PostgreSQL, traitements lourds en tâches de fond, interface réactive), adaptée à un gestionnaire de fichiers.

```
navigateur ──► web (nginx : fichiers statiques SvelteKit + proxy /api, streaming)
                 │
                 ▼
              server (Rust, axum) ──► PostgreSQL  (utilisateurs, arbre de fichiers, partages, jobs)
                 │                        ▲
                 ▼                        │ file de tâches (SKIP LOCKED + LISTEN/NOTIFY)
        dossier UPLOAD_LOCATION ◄──── worker (Rust) : miniatures, empreintes, indexation, nettoyage
        files/ cache/ tmp/
```

| Immich | Drivich | Pourquoi |
|---|---|---|
| PostgreSQL + Redis (BullMQ) | PostgreSQL seul : table `jobs` (`FOR UPDATE SKIP LOCKED`, `LISTEN/NOTIFY`) | un service de moins, moins de RAM ; Redis restera ajoutable |
| service ML Python | — | inutile pour des fichiers |
| serveur NestJS | `drivich-server` (Rust/axum) + `drivich-worker` | CPU/RAM faibles, un binaire statique par service |
| web SvelteKit | web SvelteKit (SPA) servi par nginx | proxy en flux pour les gros fichiers |

## Séparation des responsabilités

- **Octets des fichiers** : disque, adressés par identifiant de blob (`files/ab/cd/<uuid>`), jamais par nom → renommer/déplacer ne touche pas au disque, aucun chemin ne peut sortir du dossier de données. Écriture atomique (fichier temporaire puis `rename`).
- **Métadonnées** : PostgreSQL (`nodes`, `blobs`, `shares`, `share_links`, `upload_sessions`, `jobs`, `settings`, `users`, `sessions`).
- **Tâches de fond** : file dans PostgreSQL, verrou à bail (un worker mort libère ses tâches), reprises avec délai exponentiel, déduplication, tâches périodiques.

## Points clés

- **Arbre** : `nodes.parent_id` ; `NULL` = racine de « Mes fichiers ». Corbeille : le dossier supprimé et tout ce qu'il contient reçoivent le même `trash_root_id` ; seule la racine de corbeille est listée, la restauration remet exactement ce qui a été supprimé.
- **CSRF** (`extract.rs`) : toute requête modifiante porte `X-Drivich-CSRF` ; en plus, celle qu'un navigateur annonce comme venant d'une autre origine est refusée (403) : `Sec-Fetch-Site` autre que `same-origin`/`none`, ou à défaut `Origin` différent de `Host` (port ignoré ; `X-Forwarded-Host` seulement si `DRIVICH_TRUST_PROXY`). Les scripts n'envoient ni l'un ni l'autre. Exception : le rappel ONLYOFFICE, authentifié par jeton signé.
- **Réglages fixés par l'environnement** (comme `IMMICH_CONFIG_*` d'Immich 4) : `DRIVICH_CONFIG_ALLOW_SIGNUP`, `DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES` et `DRIVICH_CONFIG_IMMICH_URL` sont validés au démarrage (une valeur invalide empêche le serveur de démarrer) puis écrits dans `settings` : tous les lecteurs, worker compris, voient la même valeur sans code particulier. L'API liste ces clés dans `locked` et refuse de les modifier ; retirer la variable garde la dernière valeur et la rend de nouveau modifiable.
- **Installation** : `setup_complete` (table `settings`) est posé dans la même instruction SQL que la création du premier administrateur ; `/auth/setup` reste fermé ensuite, même si plus aucun compte n'existe.
- **Permissions** (`perms.rs`) : propriétaire, ou partage sur le nœud ou un de ses ancêtres (CTE récursive). Rôle insuffisant → 403 ; aucun accès → 404 (pas de fuite d'existence). Éléments en corbeille visibles du seul propriétaire.
- **Téléversement reprenable** : `POST /uploads` → `PATCH` par blocs avec `Upload-Offset` → `HEAD` pour reprendre. La longueur du fichier `.part` sur disque fait foi ; finalisation atomique (rename + insertion `blobs`/`nodes` dans une transaction). Quota et taille maximale vérifiés avant d'écrire.
- **Téléchargement** : flux depuis le disque, `Range` (une plage), `ETag`, `If-None-Match`, `If-Range`. Les types dangereux (HTML, XML) sont servis en `text/plain`, le SVG sous CSP `sandbox`.
- **Pagination** : par curseur *keyset* (dossiers d'abord, puis tri, puis id) → coût constant même avec des centaines de milliers de fichiers ; la recherche aussi (rang de correspondance du nom, puis date de modification, puis id, dans un curseur opaque, comme Immich 4).
- **Recherche** (`search.rs`) : noms (sous-chaîne, index trigramme `pg_trgm`), contenu des fichiers texte (`tsvector`), filtres type/propriétaire/date/emplacement. Le périmètre de droits est appliqué **en SQL** (propriétaire ∪ partagés), jamais après coup.
- **Miniatures** : décodage borné (pixels et mémoire), exécuté sur des threads bloquants ; vidéos via `ffmpeg` si présent, PDF (première page) via `pdftoppm` (poppler-utils, installé dans l'image du worker) ; états `pending/ready/failed/unsupported` pour ne jamais réessayer indéfiniment.
- **Version et mises à jour** : `drivich_core::VERSION` vaut `DRIVICH_VERSION` si elle est définie à la compilation (le workflow `release.yml` y met le tag sans le `v`, via un `ARG` des Dockerfiles), sinon la version de `Cargo.toml`. La barre latérale affiche « Serveur en ligne » et cette version ; pour un **administrateur**, le navigateur interroge l'API des releases GitHub (`web/src/lib/updates.ts`, cache de 12 h dans `localStorage`) et affiche « Nouvelle mise à jour ! » si une version plus récente existe. Il lit les notes de **toutes** les versions entre la sienne et la dernière : si l'une contient la section `🚨 Changements incompatibles` (recopiée de `docs/UPGRADING.md` par `release.yml`, ou la catégorie du libellé `breaking-change`), il ajoute « Changement incompatible » avec un lien vers ses notes, même quand on saute plusieurs versions. Le serveur ne fait aucune requête sortante (pas de pile TLS) ; en contrepartie GitHub voit l'adresse IP de l'administrateur. Aucune vérification dans la démo.
- **Stockage affiché** : la barre latérale et le menu du compte montrent ce que Drivich stocke pour l'utilisateur (`used_bytes`), rapporté au quota ou, sans quota, à la capacité du disque ; l'alerte « presque plein » se base sur le disque. La page Paramètres › Stockage détaille aussi « autres données ».
- **Mémoire** : aucun fichier ni aucune miniature entière n'est chargé en mémoire (flux, blocs de 8 Mo côté client, 256 Ko côté serveur, listes paginées côté web).

## Limites connues et pistes

- Application mobile native (Flutter) : l'interface web est responsive et installable (PWA) en attendant. Extraction du texte des PDF et des documents Office pour la recherche.
- Commentaires : pas de fils de réponses, de mentions ni de notifications ; lisibles par tout lecteur de l'élément.
- Versions : pas de nom ni d'auteur par version (seulement la date) ; l'aperçu et l'édition Office ne sont pas proposés via les liens publics ; une version enregistrée par ONLYOFFICE est attribuée au dernier éditeur.
- L'étiquette de rôle des résultats de recherche pour les éléments partagés est prudente (`viewer`) ; les actions sont de toute façon revérifiées côté serveur.
- Les favoris sont personnels au propriétaire ; « Récents » ne couvre que ses propres fichiers.
- Le déplacement n'est proposé que pour ses propres éléments.
- Menu contextuel : proche de celui de Drive. Manquent encore « Rechercher dans le dossier » (le paramètre `in_folder` de l'API ne couvre que les enfants directs et aucune interface ne l'utilise : il faut une recherche récursive dans `search.rs` et un périmètre dans la barre de recherche), « Activité » (aucun journal des actions), « Verrouiller », « Ajouter un raccourci » et la couleur de dossier (rien de tout cela n'existe dans le modèle de données). « Ouvrir avec » n'aurait qu'une entrée tant qu'il n'y a qu'un lecteur ou éditeur par type de fichier ; « Demander à Gemini » et « Limites de sécurité » n'ont pas d'équivalent.
- Copie (`POST /nodes/{id}/copy`) : fichiers seulement, comme dans Drive. La copie est un nouveau fichier sans versions, commentaires, description, favori ni partages ; ses octets sont réellement dupliqués (jamais de blob partagé : la clé de document ONLYOFFICE est l'identifiant du blob), donc un gros fichier occupe autant de place que l'original et compte dans le quota. Le nom « Copie de … » est choisi par l'interface, dans la langue de l'utilisateur. « Copier le lien » copie une adresse de l'application (`/drive/folders/<id>` ou `/file/<id>`) qui ne fonctionne que pour les personnes ayant déjà accès : ce n'est pas un lien public (voir Partager).
- SvelteKit : l'option `replaceState` de `goto` est obsolète au profit de `replace` (avertissement en développement) ; 7 appels dans 4 fichiers restent à migrer (`+layout.svelte`, `login`, `search`, `setup`). `svelte-kit sync` signale aussi que `web/tsconfig.json` devrait exclure `src/service-worker`.
- CSP du web (`nginx.conf.template`, interface seulement, pas les pages ONLYOFFICE) : `script-src` autorise l'inline (amorce SvelteKit et script de thème de `app.html`) ; un mode à empreintes (`kit.csp`) serait plus strict. `img-src` accepte toute origine, car l'icône Immich vient de l'adresse réglée par chaque utilisateur. HSTS (sans `includeSubDomains`) n'est envoyé que si `DRIVICH_COOKIE_SECURE=true`.
- Le schéma OpenAPI est généré par `utoipa` à partir de descriptions de chemins écrites à côté des routes (`openapi.rs`) ; un test garantit que `docs/openapi.json` est à jour, mais il ne vérifie pas que chaque route réelle y figure.
- Rejouer la recherche sur plusieurs millions de lignes mérite un `EXPLAIN` et éventuellement `SearchBackend` (Meilisearch/Tantivy/pgvector) : l'accès est isolé dans `search.rs`.

## Comparaison avec le dépôt d'Immich (audit)

Drivich **n'est pas une copie** de l'architecture d'Immich : il en reprend les principes et les leçons, adaptés à un gestionnaire de fichiers. Sources lues : le dépôt `immich-app/immich` (arborescence, `docker/docker-compose.yml`, `web/static`) et la documentation `docs.immich.app` (architecture, prérequis, proxy inverse, sauvegarde, intégrité du système, variables d'environnement).

### Structure du dépôt

| Immich | Drivich | Écart |
|---|---|---|
| monorepo : `server/`, `web/`, `mobile/`, `machine-learning/`, `cli`, `open-api/`, `docker/`, `docs/`, `e2e/`, `i18n/`, `design/`, `deployment/`, `.github/` | `crates/` (core, server, worker), `web/`, `server/` et `worker/` (Dockerfile), `compose/`, `docs/`, `scripts/`, `assets/`, `.github/` | pas de mobile, de CLI, de service ML (hors périmètre) ; `scripts/smoke.sh` tient lieu d'`e2e/` |
| un Dockerfile par service dans le dossier du service | idem (`server/`, `worker/`, `web/`) | aligné |
| `docker/docker-compose.yml` + `example.env`, un seul fichier | `docker-compose.yml` central qui `include` deux stacks + `.env.example` | **choix de l'utilisateur** (deux stacks) ; impose Compose ≥ 2.20 (documenté) |
| images publiées sur ghcr, compose « release » | `release.yml` publie `ghcr.io/theo-lbg/drivich-{server,worker,web}` (amd64 + arm64) sur étiquette `v*` ; la release joint `deployment/docker-compose.release.yml` (sous le nom `docker-compose.yml`, épinglé à sa version), `example.env` et `init-env.sh` | **ajouté** (rien n'est publié tant qu'aucune étiquette n'est poussée) |
| `renovate.json`, `CODEOWNERS`, modèles d'issues/PR, `.editorconfig`, `.gitattributes` | `.github/dependabot.yml`, `CODEOWNERS`, modèles, `.editorconfig`, `.gitattributes` | **ajoutés par cet audit** |

### Services et données

| Immich | Drivich |
|---|---|
| `immich-server` (API) + `immich-microservices` (tâches, ne traite pas l'API ni les crons) | `drivich-server` (API seule) + `drivich-worker` (tâches **et** planification des tâches périodiques) |
| PostgreSQL + Redis/BullMQ | PostgreSQL seul (file `jobs`, `SKIP LOCKED`, `LISTEN/NOTIFY`) |
| NestJS + Kysely (constructeur de requêtes), architecture « hexagonale » : `repositories` (technique) / `services` (métier) | Rust/axum + sqlx ; **écart** : le SQL est dans les mêmes modules que la logique (`drivich-core`), sans couche `repositories` séparée |
| schéma OpenAPI généré depuis les DTO, clients générés | **repris** : `utoipa` → `docs/openapi.json` (test d'actualité) → `openapi-typescript` ; les types du frontend restent écrits à la main mais un contrôle de compilation compare leurs champs au schéma |
| migrations de schéma versionnées | idem (`sqlx`, verrou consultatif ; `build.rs` force la recompilation quand une migration est ajoutée) |
| photos stockées sous `upload/`, `library/`, `thumbs/`, `encoded-video/`, `profile/`, `backups/` | `files/` (identifiants de blobs), `cache/thumbs/` et `cache/previews/` (montable à part : `CACHE_LOCATION`, comme le `/cache` d'Immich 4), `tmp/uploads/`, `avatars/` |
| sauvegardes automatiques de la base (quotidiennes, 14 conservées) | **repris** : le worker lance `pg_dump` (format custom) chaque jour dans `backups/`, conserve les 14 derniers, liste et téléchargement dans l'administration ; la restauration reste manuelle (`pg_restore`) |
| page « Job Queues » (pause, concurrence par file) | **repris** : pause et limite de concurrence par type de tâche (administration), en plus de la relance des échecs |
| interface traduite (`i18n/`) | **repris** : fr (défaut), en, es, de ; JSON par langue, repli sur l'anglais, préférence par utilisateur, contrôle `npm run check:i18n` |

### Pièges connus d'Immich et traitement dans Drivich

| Piège (documentation Immich) | Traitement |
|---|---|
| volume non monté ou droits incorrects : une bibliothèque vide est créée en silence → **vérification de montage** avec fichiers `.immich` (`IMMICH_IGNORE_MOUNT_CHECK_ERRORS`) | **repris** : marqueurs `.drivich`, refus de démarrer si la base connaît des fichiers mais que `files/` est vide, `DRIVICH_IGNORE_MOUNT_CHECK_ERRORS` ; testé |
| base de données sur un partage réseau ou NTFS/FAT : interdit | avertissement dans le README et `.env.example` |
| Postgres exige beaucoup de mémoire partagée | `shm_size: 128mb` (comme Immich) ; limite mémoire de la base documentée |
| proxy inverse : corps de requête illimité, pas de tamponnage des envois, délais longs, en-têtes `X-Forwarded-*` | `client_max_body_size 0`, `proxy_request_buffering off`, délais d'une heure, en-têtes transmis (nginx du conteneur `web`) |
| les sauvegardes de base ne contiennent pas les fichiers ; ordre base puis fichiers ; vignettes reconstruisibles | documenté (README) |
| changement de version majeure de PostgreSQL | avertissement ; image épinglée par empreinte |
| mot de passe de base avec caractères spéciaux (URL de connexion) | `init-env.sh` génère du `A-Za-z0-9` ; consigne dans `.env.example` |
| fuseau horaire des journaux et des tâches | variable `TZ` transmise à tous les conteneurs |
| anciens `docker-compose` v1 | prérequis explicite : `docker compose` (plugin) ≥ 2.20 |
| WebSocket pour les notifications temps réel | non utilisé (l'interface se rafraîchit par requêtes) |

### Ce qui reste, et ce qui a été écarté volontairement

- **Séparation `repositories` / `services`** : *non faite, par choix*. Elle sert à Immich pour tester sans base et pour changer de moteur ; Drivich n'a qu'un moteur (PostgreSQL, dont `pg_trgm` et `tsvector` sont indispensables) et ses tests d'intégration passent par une vraie base. Découper aujourd'hui ajouterait du code et un risque de régression sans bénéfice mesurable ; à reconsidérer si un second moteur ou des tests unitaires isolés deviennent nécessaires.
- Restauration guidée d'un dump depuis l'interface (aujourd'hui `pg_restore` à la main).
- Vérifier par un test que chaque route réelle est décrite dans le schéma OpenAPI.

## Contrôle de sécurité (2026-10-20)

Fait : `npm audit` (0), RustSec via `cargo audit` (aucune vulnérabilité compilée : `rsa` n'est que dans `Cargo.lock` via sqlx-mysql, non utilisé ; `paste` est un macro de build non maintenu), Trivy sur les images (0 HIGH/CRITICAL corrigeable après mise à jour de la base nginx et `apt-get upgrade`), et confrontation avec des failles publiées d'Immich (OAuth `state`, mot de passe en URL, élévation de clé d'API, XSS via métadonnées, accès hors périmètre via lien partagé) : Drivich n'a ni OAuth ni clés d'API ; les noms sont échappés par Svelte ; les liens publics sont limités au sous-arbre et refusent révoqué/expiré/corbeille ; les jetons de lien ne sont plus écrits dans les journaux.
Pas fait : audit indépendant, test d'intrusion, fuzzing. À refaire à chaque mise à jour (`dependabot` + CI).

### Zip, versions, commentaires, aperçu Office : choix de conception et de sécurité

- **Zip** : `drivich_core::archive` liste l'arbre (récursion SQL bornée à 64 niveaux et 50 000 entrées, éléments à la corbeille exclus) après autorisation de chaque racine ; les noms sont assainis (`/`, `\`, contrôles → `_`) et dédoublonnés sans tenir compte de la casse. Un fil bloquant écrit l'archive (deflate niveau 1, zip64 au-delà de 4 Gio) dans un canal borné : mémoire constante et contre-pression si le client est lent ; si le client part, l'écriture s'arrête. Nombre d'archives simultanées limité par un sémaphore.
- **Versions** : le nœud pointe toujours sur le blob courant ; remplacer un fichier archive l'ancien blob dans `node_versions` (transaction, verrou de ligne). Les blobs ne sont supprimés que s'il n'est référencé ni par un nœud ni par une version ; la suppression définitive, le vidage de la corbeille, la purge et le ramasse-miettes en tiennent compte (testé). Le quota compte les versions.
- **Commentaires** : texte brut (échappé par Svelte, jamais interprété), 4 000 caractères, 1 000 par élément ; accès décidé par `perms::authorize`, donc un tiers reçoit 404.
- **Aperçu Office** : LibreOffice tourne **uniquement dans le worker** (utilisateur non root, réseau `internal` dans les compose fournis, mémoire limitée, un document à la fois, 180 s maximum, entrée ≤ 100 Mio, sortie ≤ 300 Mio, résultat vérifié `%PDF-`). L'extension du fichier d'entrée vient du type MIME, jamais du nom fourni. Un échec est définitif pour ce contenu (pas de nouvelle tentative automatique). Les formats Office restent un format d'analyse risqué : ne branchez pas le worker sur un réseau sortant et gardez `WITH_OFFICE=false` si vous n'en avez pas besoin.
- **Édition Office (ONLYOFFICE)** : optionnelle, activée par `DRIVICH_ONLYOFFICE_JWT_SECRET` (≥ 16 caractères) et le profil compose `office`. `GET /nodes/{id}/office` renvoie la configuration de l'éditeur signée en JWT HS256 (mode `edit` à partir du rôle éditeur, sinon `view`) ; la clé du document est l'identifiant du blob courant, donc elle change à chaque enregistrement. Le Document Server n'a pas de session : il lit le fichier via `/office/file/{jeton}` et rappelle `/office/callback/{jeton}`, deux jetons signés valables 12 h et liés au nœud et au blob ; le callback (exempté du contrôle CSRF) n'est accepté que si le corps est lui-même signé par le Document Server avec le secret partagé. Le document enregistré (statuts 2 et 6) est téléchargé depuis l'adresse **interne** du Document Server (l'origine annoncée est ignorée, pas de SSRF) et passe par le chemin d'upload normal : nouvelle version, droits d'éditeur et quota revérifiés. HMAC-SHA256 implémenté sur `sha2` et testé contre le RFC 4231.
- **PWA** : le service worker ne met en cache que la sortie de build ; `/api/` n'est jamais intercepté.

Contrôle du 2026-10-20 (après ces fonctions) : `npm audit` 0 ; RustSec : `zip` 7.4 avait des avis (extraction, non utilisée ici) → passé en 9.x ; reste `rsa` (présent uniquement dans `Cargo.lock` via sqlx-mysql, non compilé) et `paste` (macro de build non maintenue) ; Trivy sur les trois images : 0 HIGH/CRITICAL corrigeable ; test réel d'un .docx converti en PDF dans le worker, d'un dossier de 600 Mo en .zip (≈ 32 Mio de RAM côté serveur), et smoke test 99/99.
