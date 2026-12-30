#pragma once
#include "asiodrivers.h"
#include "asio.h"

// Helper function to wrap confusing preprocessor
extern "C" ASIOError get_sample_rate(double * rate);

// Helper function to wrap confusing preprocessor
extern "C" ASIOError set_sample_rate(double rate);

// Helper function to wrap confusing preprocessor
extern "C" ASIOError can_sample_rate(double rate);

extern "C" bool load_asio_driver(char * name);
extern "C" void remove_current_driver();
extern "C" long get_driver_names(char **names, long maxDrivers);

// PARCHE RUSTBEAT: abre la ventana de ajustes propia del driver ASIO cargado (botón "Mostrar
// panel ASIO" en Ajustes de audio). Requiere un driver ya cargado; si no lo hay o el driver no
// ofrece panel, ASIOControlPanel() devuelve ASE_NotPresent, que no es un fallo del enlazado.
extern "C" ASIOError show_control_panel();