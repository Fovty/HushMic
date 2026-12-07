tray-title = HushMic
tray-title-bypass = HushMic (supresión de ruido desactivada)
tray-title-muted = HushMic (silenciado)
tray-mode-suppress = Reducción de ruido
tray-mode-bypass = Supresión de ruido desactivada
tray-mode-mute = Silenciar
tray-mode-off = Apagar HushMic
tray-microphone = Micrófono
tray-system-default = Predeterminado del sistema
tray-strength-medium = Media
tray-strength-strong = Fuerte
tray-strength-maximum = Máxima
notify-mictest-title = Prueba de micrófono
notify-mictest-failed-title = Prueba de micrófono fallida
notify-mictest-recording-body = Grabando { $secs } segundos — habla en tu micrófono…
notify-mictest-playing-raw-body = Reproduciendo la grabación sin procesar (sin HushMic)…
notify-mictest-playing-clean-body = Reproduciendo la grabación filtrada (lo que escuchan tus aplicaciones)…
notify-mictest-finished-body = Prueba de micrófono finalizada — la segunda reproducción debería tener mucho menos ruido de fondo.
notify-mictest-cancelled-body = Detenida — la configuración de audio cambió durante la prueba.
notify-mictest-blocked-running = Ya se está realizando una prueba de micrófono.
notify-mictest-blocked-disabled = Activa primero la reducción de ruido — la prueba compara el micrófono sin procesar con la salida filtrada de HushMic.
notify-mictest-blocked-no-node = El micrófono virtual de HushMic aún no está listo — inténtalo de nuevo en unos segundos.
notify-mictest-blocked-no-probe = No se pudo consultar PipeWire para obtener los micrófonos — ¿está PipeWire en ejecución?
notify-no-feeder-body = No se pudo encontrar el micrófono que alimenta a HushMic.
notify-chain-failed-summary = HushMic no pudo iniciar el micrófono virtual
notify-chain-stuck-summary = HushMic pierde continuamente el micrófono virtual
notify-chain-stuck-body = Recrearlo falla repetidamente — ¿está PipeWire en ejecución? Ejecuta `hushmic --doctor` desde una terminal para más detalles.
notify-chain-flapping-summary = HushMic reinicia continuamente el micrófono virtual
notify-chain-flapping-body = Ha fallado y se ha recreado varias veces en los últimos minutos — la configuración de audio puede ser inestable. Ejecuta `hushmic --doctor` desde una terminal para más detalles.
notify-running-again-summary = HushMic se está ejecutando de nuevo
notify-running-again-body = El micrófono virtual está operativo de nuevo.
notify-reroute-summary = Otra aplicación está redirigiendo el micrófono de HushMic
notify-reroute-body = Una herramienta de audio en ejecución (¿EasyEffects?) está redirigiendo continuamente la entrada de HushMic hacia sí misma. En EasyEffects, desactiva "Process All Input Streams" (o excluye hushmic_input) y reinicia HushMic.
notify-mic-fallback-body = Tu micrófono se desconectó — HushMic está usando el predeterminado del sistema por ahora.
notify-mic-return-body = Tu micrófono ha vuelto — HushMic ha vuelto a usarlo.
notify-shortcuts-title = Atajos de HushMic
notify-shortcuts-body = Este escritorio no puede abrir el editor de atajos desde aquí. Busca HushMic en la configuración de atajos de teclado de tu sistema para cambiar las teclas.
notify-autostart-denied-title = No se permitió el inicio automático
notify-autostart-denied-body = El escritorio denegó la solicitud de inicio automático de HushMic. Puedes permitirlo en la configuración de tu sistema, en permisos de aplicaciones / aplicaciones en segundo plano.
tray-title-light = HushMic (modelo ligero)
notify-no-tray-title = HushMic se está ejecutando sin un icono en la bandeja del sistema
notify-no-tray-body = No se encontró ninguna bandeja del sistema. Contrólalo desde un terminal con los comandos hushmic status, mode y config. En GNOME, la extensión 'AppIndicator and KStatusNotifierItem Support' agrega una bandeja.
tray-title-attention = HushMic (requiere atención)
tray-title-unfiltered = HushMic (supresión de ruido en pausa)
tray-status-attention = Requiere atención
tray-status-reconnecting = Reconectando…
tray-status-unplugged = { $device } desconectado
tray-status-standin = { $device } desconectado - usando { $standin }
tray-status-silent = Sin sonido de { $mic }
tray-tip = HushMic: { $state }
tray-tip-on = activa
tray-tip-off = desactivada
tray-tip-muted = silenciado
tray-tip-bypass = supresión de ruido desactivada
tray-tip-unfiltered = supresión de ruido en pausa por ahora
tray-tip-attention = requiere atención
tray-status-light = Usando Light por ahora
tray-status-unfiltered = Supresión de ruido en pausa por ahora
tray-status-cleaning =
    { $count ->
        [one] Limpiando 1 archivo...
       *[other] Limpiando { $count } archivos...
    }
tray-open = Abrir HushMic
tray-system-default-named = Predeterminado del sistema ({ $device })
tray-mic-absent = { $device } · desconectado
tray-strength-menu = Intensidad
tray-strength-gentle = Suave
tray-quit-hushmic = Salir de HushMic
rail-sections = Secciones
rail-live = En vivo
rail-speakers = Altavoces
rail-files = Archivos
rail-settings = Ajustes
rail-more = Más
rail-turn-off = Apagar HushMic
rail-quit = Salir de HushMic
rail-turn-off-about-tray = Mantiene HushMic en la bandeja
rail-turn-off-about-running = Mantiene HushMic en ejecución
rail-quit-key = Ctrl+Q
quit-ask-title = ¿Salir de HushMic?
quit-ask-body =
    { $count ->
        [one] Salir quita de ella el micrófono de HushMic. Tu llamada escuchará tu micrófono directamente, con el ruido.
       *[other] Salir quita de ellas el micrófono de HushMic. Escucharán tu micrófono directamente, con el ruido.
    }
off-ask-title = ¿Apagar HushMic?
off-ask-body =
    { $count ->
        [one] Apagarlo quita de ella el micrófono de HushMic. Tu llamada escuchará tu micrófono directamente, con el ruido.
       *[other] Apagarlo quita de ellas el micrófono de HushMic. Escucharán tu micrófono directamente, con el ruido.
    }
off-ask-turn-off = Apagar
quit-ask-means = Salir cierra HushMic por completo.
off-ask-means-tray = Apagar deja HushMic en la bandeja, para que puedas volver a encenderlo.
off-ask-means-running = Apagar deja HushMic en ejecución, para que puedas volver a encenderlo.
quit-ask-files =
    { $count ->
        [one] 1 archivo aún se está limpiando.
       *[other] { $count } archivos aún se están limpiando.
    }
quit-ask-quit = Salir
quit-ask-cancel = Cancelar
pill-on = Activado
pill-bypass = Supresión de ruido desactivada
pill-muted = Silenciado
pill-off = Desactivado
pill-starting = Iniciando
pill-reconnecting = Reconectando
pill-unfiltered = En pausa
pill-stopped = Detenido
rail-mark-name = HushMic: { $state }
mark-needs-attention = HushMic requiere atención
launch-starting = Iniciando…
live-title-on = Eliminando el ruido de fondo.
live-title-ready = Listo.
live-sub-no-app = Ninguna aplicación está usando HushMic en este momento.
live-sub-apps-two = { $app1 } y { $app2 } están usando HushMic.
live-sub-apps-many = { $count } aplicaciones están usando HushMic.
live-title-silent = Sin sonido de { $mic }.
live-title-silent-plain = Sin sonido de tu micrófono.
live-title-fallback = Usando { $device }. { $mic } está desconectado.
live-title-fallback-plain = Usando otro micrófono.
live-sub-silent = Comprueba que esté encendido.
live-title-bypass = La supresión de ruido está desactivada.
live-sub-bypass = Las aplicaciones escuchan tu micrófono sin procesar.
live-title-muted = Silenciado.
live-sub-muted = Las aplicaciones que usan HushMic escuchan silencio.
live-sub-muted-direct =
    { $count ->
        [one] { $apps } usa tu micrófono directamente y aún te escucha.
       *[other] { $apps } usan tu micrófono directamente y aún te escuchan.
    }
live-title-unfiltered = Supresión de ruido en pausa por ahora.
live-title-starting = Iniciando.
live-sub-starting = Conectando con tu micrófono…
live-title-reconnecting = Reconectando.
live-sub-reconnecting = Configurando el micrófono de nuevo…
live-sub-no-picture = Sin imagen con esta versión de PipeWire. La supresión de ruido funciona con normalidad.
live-title-off = HushMic está desactivado.
live-title-stopped = La supresión de ruido está detenida.
live-stopped-tip = HushMic está detenido.
live-title-running-again = Ejecutándose de nuevo.
live-flapping-lead = HushMic sigue reiniciando su micrófono.
live-flapping-body = Tu configuración de audio puede ser inestable.
live-sub-off = Las aplicaciones pueden usar HushMic cuando esté activado.
live-mute = Silenciar
live-muted = Silenciar
live-apps-muted = Nada, silenciado
live-apps-unfiltered = { $apps } · sin filtrar
live-apps-unfiltered-none = Sin filtrar
live-unmute = Activar sonido
live-switch = Supresión de ruido
live-turn-on = Activar HushMic
live-pic-on = HushMic está eliminando el ruido de fondo para tus aplicaciones.
live-pic-ready = HushMic está listo. Ninguna aplicación lo está usando.
live-pic-bypass = La supresión de ruido está desactivada: las aplicaciones escuchan el micrófono sin procesar.
live-pic-unfiltered = La supresión de ruido está en pausa por ahora: las aplicaciones escuchan el micrófono tal como está.
live-pic-muted = Silenciado: las aplicaciones que usan HushMic escuchan silencio.
live-pic-live = Tu micrófono a través de HushMic, en vivo.
live-pic-live-bypass = La supresión de ruido está desactivada: tu micrófono sin procesar, en vivo.
live-pic-live-unfiltered = La supresión de ruido está en pausa por ahora: tu micrófono tal como está, en vivo.
live-pic-live-muted = Silenciado: tu micrófono, en vivo; las aplicaciones escuchan silencio.
live-pic-starting = HushMic se está iniciando.
live-pic-off = HushMic está desactivado.
live-pic-mic = Micrófono: { $mic }
live-app-none = Ninguna aplicación ahora
live-app-anon = Una aplicación
live-app-two = { $app1 }, { $app2 }
live-app-more = { $app } +{ $count }
live-apps-all = Usando HushMic: { $apps }
live-apps-hear = Lo que escuchan las aplicaciones
