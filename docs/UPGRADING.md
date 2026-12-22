<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (c) 2026 Theo-lbg -->

# Notes de mise à jour

Ce fichier liste, version par version, ce qui demande une action de votre part en mettant à jour. Le reste des nouveautés est dans les notes de chaque [release](https://github.com/Theo-lbg/Drivich/releases), générées à partir des pull requests.

Comment il sert :

- Toute PR qui casse quelque chose (API, `docker-compose.yml`, variables, comportement d'une installation existante) ajoute une entrée sous **Non publié**, dans la section `### 🚨 Changements incompatibles`, avec ce qu'il faut faire. Sa PR porte le libellé `breaking-change` et son titre le marqueur `!` (`feat(search)!: …`).
- À la publication d'une version, renommez **Non publié** en `## vX.Y.Z` (avant 1.0, un changement incompatible fait monter le chiffre du milieu : 0.6.3 → 0.7.0). Le workflow de release recopie cette section en tête des notes de la release.
- L'application lit ces notes : un administrateur voit « Changement incompatible » sous « Nouvelle mise à jour ! » dès qu'une version plus récente que la sienne contient la section `🚨 Changements incompatibles`, même s'il saute plusieurs versions.

## Non publié

## v0.7.0

### 🚨 Changements incompatibles

- **Recherche : nouveau format de curseur.** `GET /api/v1/search` pagine désormais par curseur *keyset* : `next_cursor` est une chaîne opaque, à renvoyer telle quelle dans `cursor`. L'ancien curseur numérique (un décalage, `cursor=50`) est refusé avec une erreur 400. *À faire* : seulement si vous avez des scripts qui calculent ce décalage eux-mêmes ; l'interface web n'est pas concernée.
- **Requêtes venant d'une autre origine refusées.** Une requête modifiante (POST, PUT, PATCH, DELETE) qu'un navigateur annonce comme venant d'une autre origine reçoit 403, même avec l'en-tête `X-Drivich-CSRF` : `Sec-Fetch-Site` autre que `same-origin`, ou à défaut un `Origin` différent de `Host`. *À faire* : rien si l'interface et l'API sont servies par le même conteneur `web` (cas par défaut). Si votre reverse proxy réécrit l'en-tête `Host`, faites-lui transmettre l'en-tête d'origine (avec nginx : `proxy_set_header Host $http_host;`). Une interface hébergée sur une autre origine que l'API ne peut plus la modifier. Les scripts (`curl`…) ne sont pas concernés.
- **Second montage pour le cache.** Le serveur et le worker montent maintenant `CACHE_LOCATION` (défaut : `UPLOAD_LOCATION/cache`) sur `/data/cache`. *À faire* : si `UPLOAD_LOCATION` est le **nom d'un volume Docker** et non un dossier, définissez `CACHE_LOCATION` dans `.env` (un dossier, ou un autre volume), sinon `docker compose up` échoue. Avec un dossier, rien à faire. Si vous installez sans `init-env.sh`, créez `library/cache` vous-même avant le premier démarrage : sinon Docker le crée en root et le serveur ne peut pas y écrire.

### À savoir (sans action requise)

- **CSP sur l'interface.** nginx envoie maintenant une `Content-Security-Policy` sur les pages de l'application : seuls les scripts, styles, frames et connexions de la même origine sont permis (plus `https://api.github.com` pour la vérification des mises à jour). Une extension ou un proxy qui injecte des scripts externes dans la page sera bloqué.
- **HSTS avec `DRIVICH_COOKIE_SECURE=true`.** Dans ce cas, nginx envoie `Strict-Transport-Security` (un an, sans `includeSubDomains`) : les navigateurs qui ont visité Drivich en HTTPS refuseront ensuite le HTTP sur cette adresse. Ne l'activez que si vous restez en HTTPS.
- **Installation terminée mémorisée.** La page de création du compte administrateur ne se rouvre plus, même si plus aucun compte n'existe. Une migration pose l'indicateur pour les instances existantes.
- **Mots de passe faits seulement d'espaces refusés** à la création et au changement de mot de passe. Les comptes existants ne sont pas touchés.
- **Nouvelles variables facultatives** : `CACHE_LOCATION`, `DRIVICH_CONFIG_ALLOW_SIGNUP`, `DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES`, `DRIVICH_CONFIG_IMMICH_URL` (voir `.env.example`). Une valeur invalide dans une variable `DRIVICH_CONFIG_*` empêche le serveur de démarrer, avec un message qui nomme la variable.
