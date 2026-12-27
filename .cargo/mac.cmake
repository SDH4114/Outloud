# MLX brings its own `gguf_get_key`, and ggml has another function of that name. Linked into one program, either could end
# up with the other's callers, by the luck of the order. So ggml's gets a name of its own, and MLX's stays as it is.
if(NOT CMAKE_SOURCE_DIR MATCHES "mlx")
  add_compile_definitions(gguf_get_key=ggml_gguf_get_key)
endif()
