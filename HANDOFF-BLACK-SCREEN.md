# Handoff — écran noir GTA VI sous Victory (28 nov. 2026)

Destinataire : prochain agent / opérateur. Ce document est sanitisé : aucun chemin privé, aucun token, aucun log brut.

## 1. Objectif

Rendre le monde GTA VI réellement jouable sous Victory sur PC Windows (RTX 3060 12 Go, pilote 32.0.16.1656), profil Series S en priorité, sans casser l'infra existante.

L'utilisateur demande désormais explicitement d'utiliser **GitHub** pour les correctifs, branches et PR. Le fork est `kzhizebz-cloud/victory-royale` (push/autorisations admin). L'amont `ligmaSec/victory-royale` reste **pull: true / push: false**.

## 2. Contraintes à respecter

- Aucun agent ne merge, ne ferme de PR, ne pousse sur `main`, ne publie automatiquement.
- Validation humaine finale obligatoire ; le gate `approval_gate.py` doit rester en place.
- Ne pas toucher aux quotas Go ni relancer les tâches protégées `cc99594c41d0451bbda7ac35630d9492` et `3cf0c321369e4a7987c1ff43e8e0a2d8` (`waiting_budget`).
- Ne pas envoyer conversation, captures, logs bruts, chemins privés ni tokens au VPS.
- L'orchestrateur est le contrôleur Python/SQLite + timers systemd. Oh My Pi et OpenCode sont des harnesses/agents exécutants, pas l'orchestrateur.
- Politique d'inférence : `subscription_inference_first`, `--route auto` vers ChatGPT Plus ; Ollama local désactivé ; hybride désactivé.

## 3. Infra vérifiée

- Services actifs : `victory-platform`, `victory-api`, `victory-go-proxy`, `ollama`.
- Timers actifs : `victory-watch`, `victory-backup`, `victory-routes`, `victory-alerts`, `victory-sync`, `victory-reports`, `victory-orchestrator`.
- API : `/v1/status` 200 public, `/v1/tasks` 401 sans jeton / 200 avec jeton, dashboard `GET /` 200.
- Dernier audit : `needs_review 13`, `waiting_budget 4`, `waiting_quota 1`, `failed 1` ; 0 approbation, 0 publication.
- Routes prêtes : `chatgpt-plus-fast`, `chatgpt-plus-sol`, `opencode-deepseek`, `opencode-mimo`, `omp-go-glm`, `opencode-go-glm`.
- Routes désactivées : `opencode-ollama`, `chatgpt-ollama`, `omp-api-pending`, `opencode-go-mimo`.
- Routes OpenCode gratuites en pause jusqu'au 2026-11-29 00:00 UTC ; quota Go local épuisé. Ne pas forcer.
- Défaut corrigé pendant l'audit : la signature de `victory-orchestrator` incluait l'état de la file, ce qui provoquait une resoumission toutes les 20 min. Elle ne dépend plus que du contenu des rapports. Vérifié : deux passages consécutifs ne créent plus qu'une tâche.

## 4. GitHub

- Amont : `ligmaSec/victory-royale`, `main` = `ccfb665c85a5f3fae69ebaf64a9de998e2af133f`.
- Branche d'intégration suivie : `origin/integration/proven-runtime` = `2ca0b36e50c8ebde4c4a6468516909d4ae5d2a67`.
- Fork : `kzhizebz-cloud/victory-royale`, déjà créé et vérifié.
- PR amont #90 `THRUTHNUKE` reste ouverte, base `ccfb665…`, head `2ca0b36…`. Aucun merge, close ou push.
- Cette PR draft contient le travail diagnostique local ; **ne pas la merger en l'état** : le correctif de copie n'a pas résolu le problème.

## 5. Ce qui a été fait localement

### Build épinglé

- Release d'origine : SHA-256 `0E306E5B63AAE9AEE7DB6B631B5F2F18D2AC25B96579A8D89DAD678517C3D974`.
- Build diagnostics patché : SHA-256 `E37D40757A53176F67A0425C22B70B1494A91C12B4758CB102F551B91261E97C`.
- Révision source : `ccfb665c85a5f3fae69ebaf64a9de998e2af133f` + patch local.
- Commande de build : `cargo build --profile diag -p victory --features diagnostics`.
- `cargo fmt --check` OK.

### Correctif testé (insuffisant)

`crates/victory-gpu/src/host.rs`, fonction `Host::present` :

- Remplacement de `list.CopyResource(&back, texture)` par un `CopyTextureRegion` explicite du sous-ressource 0, avec `D3D12_BOX` limité aux dimensions communes.
- Motif repris de `crates/victory-gpu/src/capture.rs::show`.
- 28 lignes ajoutées, 1 supprimée.
- Résultat : compilation OK, exécution OK, **aucune amélioration**. La texture présentée reste noire. Ce patch n'est donc qu'un diagnostic ; il ne doit pas être présenté comme un fix.

### Agents VPS consultés

1. Tâche `25b7f2159754481eb980249ac11210b0` (route `chatgpt-plus-fast`, `needs_review`) :
   - hypothèse : `Host::present` + `CopyResource` incompatible avec le back-buffer ;
   - proposition : `CopyTextureRegion` explicite ;
   - **infirmée par les mesures**.
2. Tâche `4eb5f8a822c24a87b87368438b3f5895` (route `chatgpt-plus-fast`, `needs_review`) :
   - hypothèse : compute d'upscaling/composition FidelityFX (FSPX) non traduit, pipeline `E_FAIL`, dispatch abandonné ;
   - références citées : `pipeline.rs` (`Shader::translated`, `deserialize_compute_x`), `victory-shader/src/emit/mod.rs` (`FSPX compute module` unsupported), `draw.rs` (dispatch sans pipeline) ;
   - **plausible mais non confirmée** : aucun message FSPX n'apparaît dans les logs au niveau info. À vérifier avec `RUST_LOG` debug.

## 6. Preuves collectées

### Profil Series S

- Texture présentée : 1920×1080, format DXGI 28.
- Captures aux frames 1, 2, 4, 8, 16, 32, 64, 128, 256 : **tous les pixels à 0**.
- Donc le défaut n'est ni dans le swap chain, ni dans `Host::present`, ni dans la copie finale.
- Dump des targets à la frame 256 :
  - une cible 3840×2160 format 28, uniformément gris sombre (max 36/255) ;
  - une cible 3840×2160 format 19 entièrement noire.
- Journaux : 0 draw droppé sans host pipeline, shaders en cache (13 hits / 0 misses), DLL FidelityFX upscaler mappée avec 0 import manquant.

### Profil Series X

- Texture présentée : 3840×2160, format DXGI 28, **également noire**.
- Dump des targets à la frame 256 :
  - une cible 3840×2160 format 28 non noire (max 249/255, 99,9 % de pixels non nuls, contenu surtout en bas à droite) ;
  - une autre cible 3840×2160 format 28 noire ;
  - une cible 3840×2160 format 19 noire.
- Donc l'image existe bien dans une render target, mais la texture que le titre demande de présenter reste noire. Le défaut se situe dans la chaîne de composition entre ces targets et la surface présentée.

### Symptômes utilisateur

- Écran noir persistant après le logo.
- L'utilisateur doit appuyer sur `Entrée` pour entendre la musique du début : la title attend une entrée avant d'activer l'audio.
- Souvenir utilisateur : auparavant le début était visible, mais mal recadré, en 4/3. Cela suggère une régression ou une divergence de cadrage/format, pas seulement une absence de rendu.

## 7. Hypothèses

### Écartées

- `CreateComputePipelineState` / `draw.rs:4995` (`E_OUTOFMEMORY 0x8007000E`) : concerne un test unitaire, pas le run réel (`0 dropped without a host pipeline`).
- Traduction DXIL silencieuse : infirmée.
- `CopyResource` dans `Host::present` : le correctif n'a rien changé.

###À creuser en priorité

1. Chaîne de composition/upscaling FidelityFX : le titre rend dans une cible 3840×2160 mais présente une autre ressource noire. Vérifier le chemin FSPX et son fallback compute.
2. Descriptors bindless / UAV→SRV : la ressource source est écrite mais la cible présentée ne l'est pas. Vérifier les indices de descriptors et les transitions d'état.
3. Recadrage 4/3 historique : comparer les chemins de calcul de viewport/scissor entre l'ancien comportement et la révision épinglée.
4. Entrée requise pour l'audio : vérifier le HLE d'entrée/lifecycle ; symptôme distinct du rendu mais à documenter.

## 8. À faire par le prochain agent

1. Relire `HANDOFF-BLACK-SCREEN.md` et la PR draft associée.
2. Ne pas merger la PR draft en l'état.
3. Relancer un run diagnostics en laissant la fenêtre ouverte au moins 60 s (les tests précédents ont été fermés vers la frame 270).
4. Ajouter `RUST_LOG=victory_gpu=debug,victory_shader=debug,victory_hle=debug` au lancement pour confirmer ou infirmer les messages FSPX.
5. Tester `VICTORY_SHOW_TARGET=3840x2160-f28` en Series X pour afficher directement une target intermédiaire ; le lanceur local a déjà été préparé avec cette variable mais le test n'a pas encore été exécuté.
6. Si `VICTORY_SHOW_TARGET` affiche l'image, transformer ce chemin en correction réelle : sélectionner la target rendue comme source de présentation, puis fusionner via une PR contrôlée.
7. Si FSPX est confirmé, implémenter un fallback compute hôte (SRV source 3840×2160, UAV/RTV destination 1920×1080 ou 3840×2160 selon le profil, descriptors remappés, dispatch avec les dimensions réelles). Ne pas se contenter de remplacer `E_FAIL` par `S_OK`.
8. Créer une branche depuis le fork, ouvrir une PR, attendre validation humaine. Aucun merge automatique.

## 9. Ce qu'il ne faut pas faire

- Ne pas pousser sur `main` ni sur l'amont.
- Ne pas fermer la PR #90.
- Ne pas merger la PR draft sans validation humaine.
- Ne pas relancer les tâches `waiting_budget` protégées.
- Ne pas toucher au quota Go ni aux pauses fournisseur.
- Ne pas publier de rapport GitHub sans `/approve` humain puis `Publier-Rapport.ps1 -TaskId <id> -Publish`.
