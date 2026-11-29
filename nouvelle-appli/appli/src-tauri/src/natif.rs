//! Fonctions propres au système : Touch ID (ou mot de passe de la session) sur Mac.

/// Le Mac permet-il de vérifier l'identité (Touch ID ou mot de passe) ?
#[cfg(target_os = "macos")]
pub fn verrou_disponible() -> bool {
    use objc2_local_authentication::{LAContext, LAPolicy};
    unsafe { LAContext::new().canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication).is_ok() }
}

/// Demande Touch ID ou le mot de passe de la session. Renvoie (réussi, message d'erreur éventuel).
pub async fn authentifier(raison: &str) -> (bool, Option<String>) {
    let raison = raison.to_string();
    tauri::async_runtime::spawn_blocking(move || authentifier_bloquant(&raison)).await.unwrap_or((false, None))
}

/// Même chose, en attendant la réponse sur ce fil (les objets du système restent sur ce fil).
#[cfg(target_os = "macos")]
fn authentifier_bloquant(raison: &str) -> (bool, Option<String>) {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    let ctx = unsafe { LAContext::new() };
    if unsafe { ctx.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication) }.is_err() {
        return (false, Some("Touch ID et mot de passe indisponibles sur ce Mac".into()));
    }
    let (tx, rx) = std::sync::mpsc::channel::<(bool, Option<String>)>();
    let raison = NSString::from_str(raison);
    let bloc = RcBlock::new(move |ok: Bool, erreur: *mut NSError| {
        let message = if ok.as_bool() || erreur.is_null() {
            None
        } else {
            // Annulation par l'utilisateur (code -2) : pas de message
            let e = unsafe { &*erreur };
            if e.code() == -2 { None } else { Some(e.localizedDescription().to_string()) }
        };
        let _ = tx.send((ok.as_bool(), message));
    });
    unsafe { ctx.evaluatePolicy_localizedReason_reply(LAPolicy::DeviceOwnerAuthentication, &raison, &bloc) };
    rx.recv().unwrap_or((false, None))
}

#[cfg(not(target_os = "macos"))]
pub fn verrou_disponible() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
fn authentifier_bloquant(_raison: &str) -> (bool, Option<String>) {
    (true, None)
}

/// Fenêtre en verre, construite comme l'ancienne appli Mac : le verre (flou du bureau) est le fond de TOUTE
/// la fenêtre, barre de titre comprise. Le système lui donne alors la forme de la fenêtre (coins arrondis,
/// ombre). La page est posée dessus, sous la barre de titre, et une bande teintée comme la page passe derrière
/// les boutons fermer / réduire / plein écran (pas plus transparente que le reste).
/// À appeler sur le fil principal, juste après la création de la fenêtre.
#[cfg(target_os = "macos")]
pub fn fenetre_en_verre(fenetre: *mut std::ffi::c_void) {
    use objc2::rc::Retained;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions, NSBox, NSBoxType, NSColor,
        NSTitlePosition, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize};
    use std::ptr::NonNull;

    let Some(mtm) = MainThreadMarker::new() else { return };
    if fenetre.is_null() {
        return;
    }
    let win: &NSWindow = unsafe { &*(fenetre as *const NSWindow) };
    let Some(page) = win.contentView() else { return };

    // Le contenu couvre aussi la barre de titre (comme l'ancienne appli)
    win.setStyleMask(win.styleMask() | NSWindowStyleMask::FullSizeContentView);
    let taille = win.frame().size;
    let titre = (taille.height - win.contentLayoutRect().size.height).max(0.0);
    let (l, h) = (taille.width, taille.height);

    let verre = NSVisualEffectView::initWithFrame(mtm.alloc(), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(l, h)));
    verre.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
    verre.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    verre.setState(NSVisualEffectState::Active);
    verre.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    win.setContentView(Some(&verre));

    page.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(l, h - titre)));
    page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
    verre.addSubview(&page);

    // Teinte de la barre de titre : celle du fond de la page (42 % de noir en sombre, 42 % de gris clair en clair),
    // recalculée par le système à chaque changement de thème
    let fournisseur = block2::RcBlock::new(|apparence: NonNull<NSAppearance>| -> NonNull<NSColor> {
        let apparence = unsafe { apparence.as_ref() };
        let noms = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
        let sombre = apparence
            .bestMatchFromAppearancesWithNames(&noms)
            .is_some_and(|n| &*n == unsafe { NSAppearanceNameDarkAqua });
        let c = if sombre {
            NSColor::colorWithWhite_alpha(0.0, 0.42)
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(245.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0, 0.42)
        };
        NonNull::new(Retained::autorelease_return(c)).unwrap()
    });
    let teinte = unsafe { NSColor::colorWithName_dynamicProvider(None, &fournisseur) };
    let bande = NSBox::initWithFrame(mtm.alloc(), NSRect::new(NSPoint::new(0.0, h - titre), NSSize::new(l, titre)));
    bande.setBoxType(NSBoxType::Custom);
    bande.setTitlePosition(NSTitlePosition::NoTitle);
    bande.setBorderWidth(0.0);
    bande.setFillColor(&teinte);
    bande.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
    verre.addSubview(&bande);

    // Le clavier reste à la page
    if let Some(vue_web) = page.subviews().firstObject() {
        win.makeFirstResponder(Some(&vue_web));
    }
    win.invalidateShadow();
}
