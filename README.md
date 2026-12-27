# Rustbeat

DAW independiente en Rust, inspirado en el flujo de trabajo de FL Studio. Incluye
Channel Rack, Piano Roll, Playlist, mezclador, instrumentos internos y plugins
externos. No necesita FL Studio instalado ni otro equipo para generar audio.

## Ejecutar

```sh
cargo run --release
```

También se puede abrir directamente `target/release/rustbeat` después de
compilar con `cargo build --release`. MP3, FLAC y OGG necesitan `ffmpeg`.

### Windows

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

El compilador cruzado necesita MinGW x86-64 (incluido `windres`). El icono
personalizado aparece en la ventana y queda incrustado en el `.exe`, que se
genera en `target/x86_64-pc-windows-gnu/release/rustbeat.exe`. Los
editores de plugins VST3 y CLAP usan ventanas Win32 nativas. Consulta
`WINDOWS.txt` para la instalación y la lista de compatibilidad.

## Plugins CLAP y VST3

El selector **F8** reúne instrumentos internos, baterías, efectos y plugins externos,
con búsqueda por nombre. Los instrumentos se añaden al Channel Rack; los efectos,
al inserto seleccionado. El explorador lateral también permite añadir instrumentos
CLAP y VST3; los efectos pueden añadirse desde el mezclador. Se buscan las carpetas estándar de Linux, `~/.clap`,
`~/.vst3` y las rutas de `CLAP_PATH` / `VST3_PATH`.

Los controles genéricos permiten abrir el editor original del plugin y, con clic
derecho en un parámetro, crear un clip de automatización o vincular un controlador
MIDI. Las ventanas originales
necesitan X11 o XWayland. Si un plugin no tiene editor, se usan sus controles
genéricos. Los binarios de plugins deben ser compatibles con el sistema operativo
donde se ejecuta este DAW; no se incluye un puente para plugins de Windows.

Los proyectos guardan los estados internos que proporcionan los plugins, además
de sus controles. VST3 conserva también la identidad del plugin para rechazar
instantáneas de otro instrumento o efecto. Los parámetros MIDI ocultos de VST3
no se envían como controles de sonido. Se transmite tempo, posición, compás y
estado de reproducción a los procesadores CLAP y VST3.

Una exportación a archivo se rechaza si falta algún plugin requerido o no puede
cargarse. La reproducción conserva su funcionamiento cuando falta un plugin,
mostrando el error; un instrumento ausente no produce sonido.

## Mezcla y automatización

- Envíos a cualquier inserto, independientemente de su número. Se impiden ciclos.
- Casilla **Al Master** para enviar una pista solo a un bus y evitar duplicar su señal.
- Compensación de latencia de instrumentos y efectos externos: entradas locales,
  envíos, rutas paralelas y salidas al Master. Se incluye el retardo del adaptador
  por bloques de los efectos. La mezcla seca/húmeda alinea el camino seco con la
  latencia anunciada por el plugin.
- La exportación descuenta el retardo de compensación y alinea las pistas separadas.
- Automatización de controles externos por identificador de parámetro y de los
  controles internos. Incluye envolventes, niveles de osciladores, filtros, LFO,
  parámetros de batería y sampler, operadores FM, tono maestro y niveles de envío.
  Las bandas del EQ paramétrico ofrecen frecuencia, ganancia y Q automatizables
  desde sus controles numéricos. La Playlist ofrece curvas lineales, suaves,
  escalonadas, rápidas y lentas para los clips de automatización seleccionados.

La compensación usa la latencia comunicada por el plugin. La de VST3 se actualiza
al atender sus solicitudes de control; la de CLAP se consulta al activar la
instancia. Un cambio de latencia CLAP que requiera reactivar la instancia necesita
recargarla. La compensación no replica todos los modos de automatización,
sidechain ni monitorización de FL Studio. Si un plugin anuncia una latencia
excesiva, se desactiva la compensación para acotar la memoria; se indica en el
panel de CPU. No hay procesamiento de realimentación entre buses.

## Audio y grabación

En **Opciones → Configuración de audio** (`F10`) se eligen la salida, la entrada,
el par de salidas (1-2, 3-4… en dispositivos con más de dos canales; si el dispositivo no tiene
tantos canales suena por 1-2), la frecuencia y el búfer. La salida cambia al reiniciar; la entrada se utiliza en
la siguiente grabación. Se validan los rangos anunciados por el dispositivo; el
controlador todavía puede rechazar una configuración al abrirla.

Para grabar varias pistas desde un mismo dispositivo:

1. Seleccionar cada inserto del Mixer y activar **Grabar** en su sección de ruteo.
2. Elegir el número de entrada física, empezando por 1. Para un par consecutivo,
   activar **Estéreo (+1)**.
3. Pulsar **MIC**. Todas las pistas armadas se capturan simultáneamente.
4. Detener para insertar las tomas en la Playlist y guardar una copia WAV de cada una.

Si no hay pistas armadas, se graba el primer par de entradas en el inserto
seleccionado. Se utiliza la frecuencia nativa de la entrada, independiente de la
salida. Las asignaciones se mantienen durante la toma aunque cambie la selección.

La casilla **Escuchar** permite monitorizar la entrada a través de los efectos del
inserto, sus envíos y el Master. Puede utilizarse antes, durante y después de una
toma. La aplicación alterna entre monitorización y captura sin abrir dos entradas
simultáneas del mismo dispositivo. La monitorización admite las primeras 64
entradas y adapta su frecuencia a la salida mediante interpolación lineal. La
cola de audio es acotada; si la salida se pausa demasiado, se descarta audio
atrasado para recuperar la escucha en directo.

**Compensar grabación con tiempos del dispositivo** alinea el primer instante de
captura con el inicio de reproducción comunicado por el controlador y con la
compensación de plugins. Esto también corrige el tiempo entre abrir la entrada y
arrancar el transporte. Depende de la precisión de los timestamps del controlador;
no sustituye una medición física con un cable de retorno. Si faltan tiempos
utilizables, se conserva la posición manual y se informa al terminar.

**Adelantar grabación** aplica una corrección adicional en milisegundos: positivo
adelanta y negativo retrasa. Para conservar una calibración manual completa,
desactiva la alineación automática. El desplazamiento respeta los cambios de
tempo y la copia WAV original se conserva. En Configuración de audio también se
puede elegir la carpeta donde se guardan las grabaciones.

La captura reutiliza un conjunto de búferes y transfiere el almacenamiento a un
hilo de trabajo. Si se pierden bloques por saturación, los huecos se conservan
como silencio y se avisa al terminar. Las tomas y muestras completas permanecen
en memoria; no hay reproducción de muestras grandes desde disco.

Las preferencias están en `audio.json` dentro de `$XDG_CONFIG_HOME/rustbeat`
o `~/.config/rustbeat`, separadas de los proyectos. El indicador de CPU
muestra, al pasar el cursor, el búfer observado, su duración, los avisos del
dispositivo y la compensación. La duración del búfer no es la latencia total.

## MIDI y atajos

La entrada MIDI admite notas, sustain CC64, pitch bend y envío de mensajes de
control, programa y presión a instrumentos externos. Los instrumentos internos
admiten sustain y pitch bend; el rango es de dos semitonos salvo que el controlador lo cambie con
RPN 0 (semitonos y centésimas). Soltar una nota se dirige
al canal que la inició, aunque cambie el canal seleccionado. Los cortes de notas
CLAP dentro del bloque conservan su instante de finalización.

**Alta resolución.** Los controladores en pares MSB/LSB (CC 0–31 con CC 32–63) se leen como un valor
de 14 bits, tanto al vincularlos como al grabar su automatización; un controlador cuyo LSB nunca
llega sigue siendo de 7 bits (si otro control manda por el CC 32–63 que le corresponde, ese valor
se tomará como su LSB). El pitch bend ya era de 14 bits. Los RPN se usan para el rango del bend (RPN 0) y MPE (RPN 6). Los NRPN
(7 o 14 bits) se pueden vincular a controles como un CC: «Vincular a controlador MIDI» y mover el
control; en la lista de controladores aparecen como «NRPN n». Los CC 6, 38 y 98–101 son parte del
protocolo y no se aprenden como un CC suelto.

**MPE.** Un controlador MPE activa su zona con RPN 6 en el canal 1 (zona inferior) o 16 (superior).
Cada canal miembro lleva una sola nota: su pitch bend (±48 semitonos por defecto, o el que fije
RPN 0) mueve solo esa nota en los sintetizadores, FM y sampler internos, y el bend del canal maestro
(±2) se suma a todas. El pedal y «todas las notas fuera» del maestro valen para toda la zona. A los
plugins **CLAP** que usan notas CLAP les llegan además afinación, presión (aftertouch de canal) y
«slide» (CC 74) por nota. Los plugins VST3 y los de MIDI antiguo solo reciben el bend del maestro.
Al grabar con MIDI, el bend, la presión y el «slide» de cada nota MPE se guardan como curvas de esa
nota en el patrón. El bend se reproduce con los sintetizadores, FM y sampler internos y con los
plugins CLAP que usan notas CLAP; la presión y el «slide» solo suenan en plugins CLAP. Las curvas no se
editan: el Piano Roll dibuja la curva de bend sobre cada nota (línea azul; presión y «slide» no se
dibujan) y el botón «Quitar expresión» las borra todas en el canal. No viajan al copiar/pegar ni se escriben en .flp. El dibujo no se ha mirado en pantalla. Probado con mensajes MIDI simulados, no con un
controlador MPE real ni con un plugin que use la expresión.

Para asignar un control físico:

1. Clic derecho sobre un knob, fader o control genérico → **Vincular a controlador MIDI…**.
2. Mover el control físico. El canal y número CC se guardan en el proyecto.
3. En **Opciones → Controladores MIDI** se puede invertir el recorrido, limitar
   sus valores mínimo y máximo o quitar el vínculo.

Con **REC**, reproducción y modo **Canción**, los controles vinculados se graban
como clips de automatización en la Playlist. Los mensajes CC vinculados se aplican
en el motor de audio y no se reenvían al instrumento como controles sin asignar.
Los controles de los instrumentos internos afectan también a voces sostenidas;
no hace falta volver a disparar la nota para oír el cambio.

Atajos principales compatibles con el flujo de FL Studio:

| Atajo | Acción |
| --- | --- |
| Espacio | Reproducir / detener |
| Ctrl+Espacio | Reproducir / pausar |
| L | Patrón / canción, con el teclado musical desactivado |
| R | Activar / desactivar grabación de notas |
| Ctrl+T | Activar / desactivar teclado del ordenador como piano |
| Ctrl+M | Metrónomo |
| F4 / Ctrl+F4 | Nuevo patrón, con / sin edición del nombre |
| F2 | Editar nombre del patrón en el Channel Rack |
| F5 / F6 / F7 / F9 | Playlist / Channel Rack / Piano Roll / Mixer |
| F8 / Alt+F8 | Selector de plugins / explorador lateral |
| F10 | Configuración de audio |
| F12 | Cerrar las ventanas de trabajo y del plugin |
| Ctrl+N | Guardar una nueva versión con sufijo numérico |
| Ctrl+Alt+N | Nuevo proyecto vacío |
| F11 | Título, autor, género, enlace y notas del proyecto |
| Ctrl+R | Exportar audio |
| Ctrl+Mayús+M | Exportar MIDI |
| Ctrl+Mayús+H | Ordenar ventanas |
| P / B / D / E en Piano Roll | Dibujar / pintar / borrar / seleccionar |
| S / F en Piano Roll | Notas slide / siguiente propiedad |
| P / C / T / D / E en Playlist | Dibujar / cortar / silenciar / borrar / seleccionar |
| Ctrl+D en editores | Deseleccionar |
| Ctrl+L en Piano Roll | Legato |
| Ctrl+Q o Alt+Q en Piano Roll | Cuantizar |
| Ctrl+Arriba / Abajo en Piano Roll | Transponer una octava |

**Guardar nueva versión** conserva el archivo abierto y busca el siguiente nombre
libre (`Canción_2.flrs`, `Canción_3.flrs`…). Si el proyecto todavía no tiene ruta,
abre Guardar como. La información de F11 se guarda con el proyecto y participa
en Deshacer/Rehacer.

Los atajos de herramientas de una letra se desactivan al usar el teclado como
piano. Hay diferencias en otros atajos y en la interacción contextual respecto a
[los atajos de FL Studio](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm).

## Verificación

```sh
cargo test
```

Pruebas con plugins reales (se omiten en la ejecución normal):

```sh
xvfb-run -a cargo test clap_ -- --ignored --test-threads=1
VST3_PATH=/ruta/a/plugins xvfb-run -a cargo test vst3_ -- --ignored --test-threads=1
```

Las pruebas VST3 requieren Dragonfly Room Reverb, Nekobi y Kars. Nekobi y Kars se
pueden obtener del [proyecto DPF](https://github.com/DISTRHO/DPF-Plugins/releases).
Las pruebas cubren sonido, liberación de notas, estado, exportación, compensación
de rutas paralelas y apertura/cierre de los editores disponibles. Para comprobar captura, monitorización y la transición entre ambas con una fuente
virtual de 440 Hz, sin seleccionar el micrófono ni cambiar los dispositivos
predeterminados del sistema:

```sh
scripts/test-virtual-audio.sh
cargo test virtual_midi_link -- --ignored --test-threads=1
```

El script necesita PipeWire/PulseAudio, el plugin ALSA de PulseAudio, `pactl`,
`paplay` y `ffmpeg`. Crea y elimina sus dispositivos virtuales y archivos temporales.
También verifica que las tomas se guardan en la carpeta elegida y que se obtienen
los tiempos de captura y reproducción. La prueba MIDI usa un puerto virtual
propio del secuenciador ALSA. No se han medido interfaces físicas con cable de retorno.

## Herramientas de edición y mezcla recientes

- **Zonas fijas:** Channel Rack, Playlist (y Piano Roll en su misma zona) y Mezclador están acoplados a su zona y se adaptan al tamaño de la ventana; el contenido se desplaza dentro.
- **Explorador:** pestañas TODO · PROYECTO · PLUGINS · SONIDOS · ★ (favoritos), y reproductor de vista previa con onda, ▶/■ y volumen.
- **Piano Roll > Humanizar:** varía el momento y la velocidad de las notas (seleccionadas o todas).
- **Mezclador:** clic derecho en la cabecera de un inserto > Congelar a audio / Descongelar pista; retardo por pista de −1000 a +1000 ms (el negativo retrasa todo lo demás, así que sube la latencia); corona en el Maestro y escala en dB.
- **Protección contra cierres:** un proceso supervisor reabre Rustbeat con el último autoguardado si se cierra de forma inesperada y bloquea el plugin que se estaba cargando (HERRAMIENTAS > Desbloquear plugins). El aislamiento de plugins en procesos aparte se describe más abajo.
- **Barra de título propia** (minimizar, maximizar/restaurar, cerrar) en todas las ventanas.
- **Patrones:** un patrón nuevo nace vacío y los anteriores se conservan. Clic derecho sobre un patrón (en la barra superior o en el Playlist): renombrar, color, Clonar, Vaciar y Borrar patrón.
- **Mezclador:** las pistas se llaman «Inserción N». Cada una lleva un ecualizador de 3 bandas a la izquierda de las ranuras (gráfica de respuesta con tiradores arrastrables, faders de ganancia y mandos de frecuencia y Q; doble clic en un tirador lo deja a 0 dB). Clic en cualquier punto de una pista la selecciona; el «+» añade una inserción visible.
- **Explorador:** iconos dibujados por el propio programa (sin fuentes de iconos), barra con atrás/adelante/recargar, pestañas con recuadro naranja, buscador con lupa y estrella de favoritos.
- **Grabar:** botón circular rojo.
- **Audio:** al guardar la configuración de audio el motor se reinicia sin cerrar el programa. En Windows con Escritorio remoto (RDP) no hay entradas de grabación; usa AnyDesk/RustDesk o configura «Grabación» del audio remoto.
- **Grabar en capas:** al grabar suenan a la vez las tomas anteriores y el patrón activo (si la Playlist no tiene patrones colocados); las tomas nuevas no silencian a las anteriores, cada una va a su pista de la Playlist. Cuenta atrás de un compás activada por defecto (clic derecho en ●).
- **Exportar solo lo que quieras:** en el diálogo de exportar, «Inserciones a exportar» deja marcar una, varias o todas; la mezcla lleva solo esas y, con «Pistas por separado», solo salen sus archivos.
- **Medir latencia:** botón en la configuración de audio (salida conectada a la entrada).

## Diferencias pendientes con FL Studio

Esta versión **no es una réplica completa ni garantiza trabajar exactamente igual**.
Los proyectos `.flp` pueden abrirse directamente. Al guardarse sin cambios se
conservan sus bytes originales; con cambios compatibles se actualizan solo los
eventos conocidos y se retienen todos los eventos desconocidos. Actualmente se
pueden editar tempo, compás, nombres, volumen/pan/ruteo básicos de canales,
volumen/pan/nombre del Mixer, notas existentes, posición/duración/pista/offset
de clips y valores existentes de automatización. También se pueden añadir o quitar
notas (también la primera de un patrón que no tenía ninguna) y clips de patrón (copiando un registro de
Playlist existente), y quitar clips de audio. También se pueden añadir patrones nuevos con notas (sus
notas y su nombre se escriben donde FL guarda las de los demás) y clips de patrón que los usen; sus
pasos de la rejilla no se pueden representar y se rechazan. Se pueden añadir **canales de muestras**: el
audio se guarda como WAV en una carpeta `<nombre>_muestras` junto al archivo, y el canal se copia de uno de
muestras del propio `.flp` (con los eventos de su versión de FL) cambiándole número, nombre, muestra,
inserto y niveles; el color del inserto no se guarda. Los canales con instrumento interno (sintetizador,
batería, FM, plugins) no se pueden guardar en un `.flp`: se rechazan con un aviso. Comprobado con el importador de Rustbeat y con PyFLP sobre el demo real de FL. Añadir clips de audio, quitar clips de
automatización, añadir o quitar puntos de automatización, plugins o efectos se
rechaza al guardar en `.flp` para evitar perder estructura propietaria; se puede
guardar una copia `.flrs`. Probado solo con el importador de Rustbeat, no con FL Studio.

**Archivo > Exportar proyecto a .flp** crea un `.flp` nuevo desde cualquier proyecto de Rustbeat: tempo, compás, patrones
(pasos y notas), canales con su muestra (los audios se guardan como WAV en una carpeta `<nombre>_muestras` junto al
archivo), inserto, volumen y panorama de cada canal, y la Playlist con clips de patrón y de audio. No pasan los
instrumentos internos (quedan canales sin sonido), efectos, envíos ni automatización; el aviso lo dice al terminar.
Comprobado leyéndolo de vuelta con el importador de Rustbeat y con PyFLP (lector independiente: cabecera, tempo, título,
canales con sus muestras y patrones con sus notas; la Playlist no, porque PyFLP no conoce sus registros de 80 bytes ni
los de los demos reales de FL 25). **No se ha abierto con FL Studio**, así que puede que FL lo rechace o lo muestre distinto.

La importación sigue siendo parcial: no recupera instrumentos, efectos ni
automatizaciones de plugins. Sí importa el enrutado entre insertos (envíos y salida al Master;
si FL no guarda el nivel de un envío se toma 100 %, y el mapeo de niveles guardados no está
contrastado con FL). Conserva clips de automatización y asigna los
destinos reconocidos de tempo, volumen/pan de canales y volumen/pan del Mixer;
los demás quedan sin destino. Tampoco se incorporan los instrumentos y
contenidos exclusivos de FL Studio. El sonido puede diferir al reemplazar
instrumentos de FL por instrumentos internos o plugins Linux disponibles.

Siguen pendientes la equivalencia de todas las herramientas y gestos de edición,
la edición punto a punto de curvas de expresión, la medición
física automática de latencia, el streaming de muestras desde disco,
la exportación surround real (el motor es estéreo; sí hay WAV multicanal con un par de canales por inserto),
y las comparativas exhaustivas con una versión y edición concretas de
FL Studio. Abrir un FLP sin los mismos generadores, efectos y muestras puede producir
un resultado sonoro distinto.

**Salida por pista.** Cada inserto del Mixer tiene un selector «Salida»: Maestro (lo normal) o un par
de canales del dispositivo (1-2 … 15-16). Con un par elegido, la pista sale directa por esos canales,
ya con su volumen, panorama, efectos y compensación de retardo, y **no pasa por el Maestro ni por sus
efectos**; sus envíos siguen funcionando. Si el dispositivo no tiene esos canales, la pista sale por el
Maestro y el selector lo avisa. Al exportar o congelar, la pista se mezcla en el Maestro como siempre, así que
el audio exportado no cambia. El Maestro sale por el par elegido en Configuración de audio.

**Exportar pistas en un solo WAV multicanal:** en Exportar, con «Pistas por separado» y un formato WAV, la casilla «…en un solo WAV multicanal» escribe `nombre - multicanal.wav` (un par de canales por inserto que ha sonado, en orden) y `nombre - multicanal.txt` con qué par es cada inserto, además de la mezcla. Se prueba leyendo la cabecera y los datos; no se ha abierto en otro programa. Supera los 4 GB → da error.

Los archivos multicanal (5.1, 7.1…) se mezclan a estéreo al importarlos (ITU-R BS.775: frontales 1,
centro y envolventes 0,707, sin LFE, normalizado para no saturar) en vez de quedarse solo con el par
frontal.

El importador admite WavPack (`.wv`); si el decodificador integrado no reconoce
un formato, puede usar `ffmpeg` instalado en el sistema como alternativa.

El audio incrustado en los proyectos se guarda en float32 con compresión sin
pérdida; las copias WAV de las tomas también conservan float32 y el margen por
encima de 0 dBFS. Se siguen leyendo proyectos antiguos con audio PCM16 o listas
JSON. Los proyectos nuevos con audio comprimido requieren esta versión o una
posterior para abrirse; conservar una copia si se necesita volver a una anterior.

## Plugins en proceso aparte (activado por defecto en Linux y Windows)

En Linux los **efectos e instrumentos CLAP y VST3** se cargan en un proceso hijo (`rustbeat --plugin-host`), con su ventana
incluida. Si el plugin se cae o se cuelga (plazo de 150 ms por bloque), el efecto deja pasar la señal sin procesar y la
aplicación sigue. Con `RUSTBEAT_ISOLATE=0` se desactiva y los plugins vuelven a cargarse en el mismo proceso En Windows la conexión con el proceso del plugin va por un socket TCP de `127.0.0.1` con un token. Probado en Windows con Dragonfly Room Reverb real (CLAP y VST3): ida y vuelta de unos 75 µs por bloque, caída del plugin, y su editor abierto en el proceso aparte con el audio sonando; no probado en Windows con instrumentos ni con un plugin colgado (esa prueba usa señales de Linux). También cubre los VST3 (los instrumentos VST3 sin probar con un plugin real). La exportación y la congelación también usan procesos aparte (sin plazo de tiempo real: un plugin lento puede tardar hasta 20 s por bloque); si un plugin muere durante el render, exportar y congelar fallan con un aviso en vez de escribir una mezcla sin él. Si un plugin aislado se cae, HERRAMIENTAS > Recargar plugins caídos lo lanza de nuevo con los parámetros del proyecto. Al añadir un plugin, sus parámetros también se leen en un proceso aparte (el principal ya no lo carga). Diagnóstico sin abrir la aplicación (Linux y Windows): `rustbeat --check-plugin <archivo.clap> <id> [crash|gui|hold]` carga el plugin aislado, le pasa ruido, mide la ida y vuelta por bloque y con `crash` mata su proceso para comprobar que todo sigue, y con `gui` abre su editor en el proceso aparte y comprueba que el audio sigue (necesita escritorio). `tools/testclap` es un plugin CLAP mínimo (ganancia 0,5) para probarlo sin plugins reales. Prueba: `scripts/test-plugins.sh` (incluye los tests de aislamiento).

## Licencia

El código de Rustbeat es de [Enrique Lozano](LICENSE) y se publica con licencia **MIT**. Las bibliotecas de terceros que usa conservan sus licencias: [docs/LICENCIAS.md](docs/LICENCIAS.md). Rustbeat no está afiliado a Image-Line ni a FL Studio.
