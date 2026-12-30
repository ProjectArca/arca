#ifndef ARCA_RUNTIME_H
#define ARCA_RUNTIME_H

#include <setjmp.h>
#include <stdio.h>
#include <stdint.h>
#include <stdbool.h>
#include <string.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <signal.h>
#include <pthread.h>
#include <math.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <netinet/in.h>

#ifdef __cplusplus
extern "C" {
#endif

// Fat Closures (capturing lexical environments)
typedef struct ArcaClosure {
    void* fn;
    void* env;
} ArcaClosure;

ArcaClosure* arca_closure_new(void* fn_ptr, const void* env_data, int64_t env_size);

// Core Print & String Helpers
void arca_print_int(int64_t v);
void arca_print_string(const char* s);
void arca_println_int(int64_t v);
void arca_println_string(const char* s);

// Monotonic Time Helpers (64-bit nanosecond and millisecond resolution)
int64_t arca_time_ns(void);
int64_t arca_time_ms(void);

// Realtime epoch (wall-clock) milliseconds — presign/expiry timestamps
int64_t arca_unix_ms(void);

// Net & Socket Helpers
int32_t arca_net_socket(int32_t domain, int32_t type, int32_t protocol);
int32_t arca_net_setsockopt(int32_t fd, int32_t level, int32_t optname, void* optval, int32_t optlen);
int32_t arca_net_bind(int32_t fd, void* addr, int32_t addrlen);
int32_t arca_net_listen(int32_t fd, int32_t backlog);
int32_t arca_net_accept(int32_t fd, void* addr, void* addrlen);
int32_t arca_net_close(int32_t fd);
int32_t arca_net_write(int32_t fd, const char* buf, int32_t count);
int32_t arca_net_read(int32_t fd, void* buf, int32_t count);
int16_t arca_net_htons(int16_t hostshort);
void* arca_net_signal(int32_t sig, int32_t handler);
void arca_net_handle_async(int32_t fd);

// High-level Standard Library HTTP & TCP Abstractions
typedef struct {
    const char* method;
    const char* path;
} ArcaHttpRequest;

typedef struct {
    int32_t status;
    const char* content_type;
    const char* body;
} ArcaHttpResponse;

typedef ArcaHttpResponse (*ArcaHttpHandlerFn)(ArcaHttpRequest);

int32_t arca_std_http_serve(int32_t port);
int32_t arca_std_http_serve_handler(int32_t port, ArcaHttpHandlerFn handler);
int32_t arca_http_add_route(const char* method, const char* pattern, ArcaHttpHandlerFn handler);
int32_t arca_http_set_default_handler(ArcaHttpHandlerFn handler);

// String helpers for CRUD
void arca_scratch_begin(void);
void arca_scratch_end(void);
void* arca_scratch_alloc(size_t n);
uint64_t arca_scratch_gen(void);
int64_t arca_scratch_gen_i64(void);
const char* arca_str_own(const char* s);
const char* arca_str_retain(const char* s);
void arca_str_release(const char* s);
const char* arca_fs_read_head_tail(const char* path, int64_t head_bytes, int64_t tail_bytes);
int32_t arca_strcmp(const char* a, const char* b);
int32_t arca_starts_with(const char* s, const char* prefix);
const char* arca_strcat(const char* a, const char* b);
int32_t arca_parse_int(const char* s);
int64_t arca_parse_i64(const char* s);
const char* arca_int_to_str(int64_t n);
const char* arca_f64_to_str(double v);
const char* arca_bool_to_str(int32_t v);
int32_t arca_str_rfind(const char* s, char c);
const char* arca_str_slice(const char* s, int32_t start);

// Extended string helpers (std/string)
const char* arca_str_trim(const char* s);
int32_t arca_str_contains(const char* s, const char* sub);
int64_t arca_str_len(const char* s);
int32_t arca_ends_with(const char* s, const char* suffix);
const char* arca_str_split(const char* s, const char* delim, int index);
const char* arca_str_replace(const char* s, const char* from, const char* to);
const char* arca_str_format(const char* fmt, const char* arg);
const char* arca_str_format2(const char* fmt, const char* a, const char* b);

// Patch 1: std/string method implementations
int64_t __arca_str_is_empty(const char* s);
const char* __arca_str_at(const char* s, int64_t i);
const char* __arca_str_lower(const char* s);
const char* __arca_str_upper(const char* s);
const char* __arca_str_repeat(const char* s, int64_t n);
const char* __arca_str_lines(const char* s);
int32_t __arca_str_find(const char* s, const char* sub);
int32_t __arca_str_count(const char* s, const char* sub);
const char* __arca_hostname(void);
const char* __arca_username(void);

// Roadmap 3: Assertion API
void __arca_assert_eq(int64_t actual, int64_t expected);
void __arca_assert_throw(int64_t fn_ptr);
void __arca_match_snapshot(int64_t actual);

// std/time
void arca_sleep_ms(int64_t ms);
int64_t arca_duration_ms(int64_t ms);
int64_t arca_timer_start(void);
int64_t arca_timer_stop(int64_t timer);

// std/env
void arca_set_args(int argc, char** argv);
void arca_panic(const char* msg);
int32_t arca_env_argc(void);
const char* arca_env_get(const char* name);
int32_t arca_env_set(const char* name, const char* value);
const char* arca_current_dir(void);
const char* arca_env_args(int index);

// std/io: stdin read line
const char* arca_stdin_read_line(void);
void arca_stdout_write(const char* s);
void arca_stderr_write(const char* s);

// std/fs
int64_t arca_fs_open(const char* path, const char* mode);
int32_t arca_fs_close(int64_t handle);
int32_t arca_fs_exists(const char* path);
int32_t arca_fs_remove(const char* path);
int64_t arca_fs_read(int64_t handle, void* buf, int64_t count);
int64_t arca_fs_write(int64_t handle, const char* data, int64_t count);
int32_t arca_fs_rename(const char* old, const char* new_);
int32_t arca_fs_copy(const char* src, const char* dst);
int64_t arca_fs_metadata(const char* path);
int32_t arca_fs_mkdir(const char* path);
int32_t arca_fs_rmdir(const char* path);
const char* arca_fs_read_dir(const char* path);

// std/fs high-level wrappers
const char* file_read(const char* path);
int32_t file_write(const char* path, const char* data);
int32_t file_append(const char* path, const char* data);
int32_t file_exists(const char* path);
int32_t file_copy(const char* src, const char* dst);
int32_t file_rename(const char* old, const char* new_);
int32_t file_remove(const char* path);
int32_t file_mkdir(const char* path);

// std/encoding
const char* hex_encode(const char* data);
const char* urlencode(const char* data);
const char* urldecode(const char* data);

// std/net high-level wrappers
int32_t tcp_listen(int32_t port);
int32_t tcp_accept(int32_t fd);
const char* tcp_recv(int32_t fd);

// std/path
const char* arca_path_extension(const char* path);
const char* arca_path_filename(const char* path);
const char* arca_path_parent(const char* path);
const char* arca_path_join(const char* a, const char* b);
const char* arca_path_normalize(const char* path);

// std/process
void arca_exit(int64_t code);
int32_t arca_http_sse_begin(int32_t fd);
int32_t arca_http_sse_send(int32_t fd, const char* event, const char* data);
const char* arca_http_get(const char* url);
const char* arca_http_post(const char* url, const char* content_type, const char* body);
int32_t arca_http_stream_forward(int32_t client_fd, const char* url, const char* method, const char* body);

// Per-Request / Per-Frame Arena Allocator
void* arca_arena_create(size_t chunk_size);
void* arca_arena_alloc(void* arena_ptr, size_t size);
char* arca_arena_strdup(void* arena_ptr, const char* s);
void arca_arena_reset(void* arena_ptr);
void arca_arena_destroy(void* arena_ptr);
void* arca_request_arena(void);
void arca_request_arena_reset(void);
int64_t arca_arena_create_h(int64_t chunk_size);
int64_t arca_arena_alloc_h(int64_t arena, int64_t size);
const char* arca_arena_strdup_h(int64_t arena, const char* s);
void arca_arena_reset_h(int64_t arena);
void arca_arena_destroy_h(int64_t arena);
int64_t arca_request_arena_h(void);

// std/json
const char* arca_json_stringify(const char* s);
const char* arca_json_parse(const char* json_str, const char* key);

// Phase 3: Collections (Vec, HashMap, HashSet, Queue, Deque, BinaryHeap, LinkedList)
int64_t arca_vec_new(void);
int64_t arca_vec_len(int64_t handle);
void arca_vec_push(int64_t handle, int64_t val);
int64_t arca_vec_get(int64_t handle, int64_t index);
int64_t arca_vec_pop(int64_t handle);
void arca_vec_free(int64_t handle);

int64_t arca_map_new(void);
void arca_map_insert(int64_t handle, const char* key, int64_t val);
int64_t arca_map_get(int64_t handle, const char* key);
int32_t arca_map_contains(int64_t handle, const char* key);
int32_t arca_map_remove(int64_t handle, const char* key);
int64_t arca_map_len(int64_t handle);
void arca_map_free(int64_t handle);

int64_t arca_smap_new(void);
void arca_smap_set(int64_t handle, const char* key, const char* val);
const char* arca_smap_get(int64_t handle, const char* key);
int32_t arca_smap_contains(int64_t handle, const char* key);
int32_t arca_smap_remove(int64_t handle, const char* key);
int64_t arca_smap_len(int64_t handle);
const char* arca_smap_key_at(int64_t handle, int64_t idx);
const char* arca_smap_val_at(int64_t handle, int64_t idx);
void arca_smap_free(int64_t handle);

int64_t arca_set_new(void);
void arca_set_add(int64_t handle, const char* key);
int32_t arca_set_contains(int64_t handle, const char* key);
int64_t arca_set_len(int64_t handle);
void arca_set_free(int64_t handle);

int64_t arca_queue_new(void);
void arca_queue_push(int64_t handle, int64_t val);
int64_t arca_queue_pop(int64_t handle);
int64_t arca_queue_len(int64_t handle);
void arca_queue_free(int64_t handle);

int64_t arca_deque_new(void);
void arca_deque_push_back(int64_t handle, int64_t val);
void arca_deque_push_front(int64_t handle, int64_t val);
int64_t arca_deque_pop_back(int64_t handle);
int64_t arca_deque_pop_front(int64_t handle);
int64_t arca_deque_len(int64_t handle);
void arca_deque_free(int64_t handle);

int64_t arca_list_new(void);
void arca_list_push_back(int64_t handle, int64_t val);
void arca_list_push_front(int64_t handle, int64_t val);
int64_t arca_list_pop_back(int64_t handle);
int64_t arca_list_pop_front(int64_t handle);
int64_t arca_future_create(void);
void arca_future_complete(int64_t fut, int64_t val);
int64_t arca_future_await(int64_t fut);
void arca_scheduler_spawn(void (*func)(void*), void* arg);
void* arca_channel_create(size_t capacity);
void arca_channel_send(void* channel, int64_t val);
int64_t arca_channel_recv(void* channel);

// Error Handling Helpers
void __arca_throw(int64_t err);
int64_t __arca_get_last_error(void);
void __arca_clear_last_error(void);

/* Exceptions (`try` / `catch` / `throw`): per-thread handler stack. */
void __arca_try_push(void);
jmp_buf* __arca_try_jmpbuf(void);
void __arca_try_pop(void);
int64_t __arca_try_value(void);

// Result & Option Helpers
int64_t arca_result_ok(int64_t val);
int64_t arca_result_err(int64_t err);
int32_t arca_result_is_ok(int64_t res);
int64_t arca_result_unwrap(int64_t res);
int64_t arca_option_some(int64_t val);
int32_t arca_option_is_some(int64_t opt);

// Memory & Allocator Helpers
void* arca_mem_alloc(size_t size);
void arca_mem_free(void* ptr);

#ifdef __cplusplus
}
#endif

#endif // ARCA_RUNTIME_H

/* String functions that return memory of their own (arca_string.c). */
const char* arca_str_copy(const char* s);
int64_t arca_str_find(const char* s, const char* needle);
int64_t arca_str_find_from(const char* s, const char* needle, int64_t from);
int64_t arca_str_rfind_str(const char* s, const char* needle);
const char* arca_str_sub(const char* s, int64_t start, int64_t end);
int64_t arca_str_split_count(const char* s, const char* delim);
const char* arca_str_split_str(const char* s, const char* delim, int64_t index);
const char* arca_str_join(const char* a, const char* sep, const char* b);
const char* arca_str_lower_copy(const char* s);
const char* arca_str_upper_copy(const char* s);
const char* arca_str_left(const char* s, int64_t n);
const char* arca_str_right(const char* s, int64_t n);
const char* arca_str_trim_copy(const char* s);
const char* arca_str_replace_copy(const char* s, const char* from, const char* to);
int64_t arca_str_count(const char* s, const char* sub);
const char* arca_str_repeat_copy(const char* s, int64_t n);
const char* arca_str_insert_at(const char* s, int64_t pos, const char* ins);
const char* arca_str_remove_range(const char* s, int64_t start, int64_t end);
const char* arca_i64_to_str_copy(int64_t n);

/* ---- Standard library: helpers that return memory of their own ------------- */

/* arca_fs.c */
const char* arca_fs_read_file(const char* path);
const char* arca_fs_list_dir(const char* path);
int32_t arca_fs_is_file(const char* path);
int32_t arca_fs_is_dir(const char* path);
int64_t arca_fs_size(const char* path);
int64_t arca_fs_modified_ms(const char* path);
int32_t arca_fs_mkdir_all(const char* path);
int32_t arca_fs_remove_dir(const char* path);
const char* arca_path_name(const char* path);
const char* arca_path_dir(const char* path);
const char* arca_path_ext(const char* path);
const char* arca_path_stem(const char* path);
const char* arca_path_join_to(const char* a, const char* b);
int32_t arca_path_is_abs(const char* path);
int64_t arca_process_spawn(const char* const argv[]);

/* arca_json.c */
const char* arca_json_get(const char* json, const char* key);
int32_t arca_json_is_array(const char* json);
int64_t arca_json_array_len(const char* json);
const char* arca_json_array_get(const char* json, int64_t index);
const char* arca_json_escape(const char* s);
const char* arca_json_quote(const char* s);
const char* arca_url_encode(const char* s);
const char* arca_url_decode(const char* s);

/* arca_collections.c (StringVec + Generic List<T> + Generic Dict<V>) */
int64_t arca_svec_new(void);
void arca_svec_push(int64_t handle, const char* s);
const char* arca_svec_get(int64_t handle, int64_t idx);
void arca_svec_set(int64_t handle, int64_t idx, const char* s);
void arca_svec_append(int64_t handle, int64_t idx, const char* s);
int64_t arca_svec_len(int64_t handle);
void arca_svec_clear(int64_t handle);
void arca_svec_free(int64_t handle);

int64_t arca_glist_new(int64_t elem_size);
void* arca_glist_push_slot(int64_t handle);
void* arca_glist_get_ptr(int64_t handle, int64_t idx);
void* arca_glist_pop_ptr(int64_t handle);
int64_t arca_glist_len(int64_t handle);
void arca_glist_remove_at(int64_t handle, int64_t idx);
void arca_glist_clear(int64_t handle);
void arca_glist_free(int64_t handle);

int64_t arca_gmap_new(int64_t val_size);
void* arca_gmap_set_slot(int64_t handle, const char* key);
void* arca_gmap_get_ptr(int64_t handle, const char* key);
int32_t arca_gmap_has(int64_t handle, const char* key);
int32_t arca_gmap_remove(int64_t handle, const char* key);
int64_t arca_gmap_len(int64_t handle);
const char* arca_gmap_key_at(int64_t handle, int64_t idx);
void* arca_gmap_val_ptr_at(int64_t handle, int64_t idx);
void arca_gmap_clear(int64_t handle);
void arca_gmap_free(int64_t handle);

/* arca_runtime.c (Pure RAM Runtime Slots for Sans-I/O Frameworks) */
int64_t arca_rt_slot_get(int64_t idx);
void arca_rt_slot_set(int64_t idx, int64_t val);

/* Contiguous linear-memory arena & raw memory ops (WASM parity for Native/C99/Cranelift) */
int64_t arca_lin_alloc(int64_t bytes);
int64_t arca_lin_mark(void);
void arca_lin_reset(int64_t mark);
int64_t arca_lin_heap_ptr(void);
void arca_mem_zero(int64_t ptr, int64_t bytes);
void arca_mem_copy(int64_t dst, int64_t src, int64_t bytes);
void arca_mem_store_f32(int64_t ptr, double val);
double arca_mem_load_f32(int64_t ptr);
void arca_mem_store_f64(int64_t ptr, double val);
double arca_mem_load_f64(int64_t ptr);
void arca_mem_store_i32(int64_t ptr, int64_t val);
int64_t arca_mem_load_i32(int64_t ptr);
void arca_mem_store_u32(int64_t ptr, int64_t val);
int64_t arca_mem_load_u32(int64_t ptr);
void arca_mem_store_u8(int64_t ptr, int64_t val);
int64_t arca_mem_load_u8(int64_t ptr);
int64_t arca_f32_bits(double val);

/* arca_runtime.c (Ref-Counted Safe ArcStr) */
const char* arca_str_own(const char* s);
const char* arca_str_retain(const char* s);
void arca_str_release(const char* s);

/* arca_system.c */
int64_t arca_random_u64(void);
const char* arca_random_hex(int64_t n);
const char* arca_uuid_v4(void);
const char* arca_os_arch(void);
const char* arca_os_name(void);
int32_t arca_os_cpu_count(void);
int32_t arca_process_run(const char* cmd);
const char* arca_process_output(const char* cmd);
int32_t arca_net_close_fd(int32_t fd);

/* arca_testing.c */
int32_t __arca_check_eq(int64_t actual, int64_t expected);
int32_t __arca_check_eq_str(const char* actual, const char* expected);
int32_t __arca_check_true(int32_t cond, const char* what);
int32_t __arca_check_contains(const char* s, const char* sub);
int64_t __arca_test_checks(void);
int64_t __arca_test_failures(void);
int32_t arca_test_report(const char* name);

/* arca_regex.c */
int64_t arca_regex_compile(const char* pattern);
const char* arca_regex_last_error(void);
int32_t arca_regex_is_match(int64_t handle, const char* s);
const char* arca_regex_find(int64_t handle, const char* s);
const char* arca_regex_replace_all(int64_t handle, const char* s, const char* repl);
void arca_regex_free(int64_t handle);

/* arca_std_ext.c */
int32_t arca_env_load_dotenv(const char* path);
const char* arca_env_last_error(void);
const char* arca_time_format_iso8601(int64_t ms);
int64_t arca_time_parse_iso8601(const char* s);
int32_t arca_time_iso_ok(void);
const char* arca_time_iso_err(void);

/* arca_bytes.c */
int64_t arca_bytes_new(void);
int64_t arca_bytes_from_str(const char* s);
int64_t arca_bytes_from_hex(const char* hex);
void arca_bytes_free(int64_t h);
int64_t arca_bytes_len(int64_t h);
int64_t arca_bytes_pos(int64_t h);
void arca_bytes_seek(int64_t h, int64_t pos);
int32_t arca_bytes_had_err(int64_t h);
int32_t arca_bytes_at(int64_t h, int64_t idx);
void arca_bytes_write_u8(int64_t h, int32_t v);
void arca_bytes_write_u16_be(int64_t h, int32_t v);
void arca_bytes_write_u16_le(int64_t h, int32_t v);
void arca_bytes_write_u32_be(int64_t h, int64_t v);
void arca_bytes_write_f32_le(int64_t h, double dv);
void arca_bytes_write_f64_be(int64_t h, double dv);
void arca_bytes_write_str(int64_t h, const char* s);
void arca_bytes_append(int64_t dst_h, int64_t src_h);
int32_t arca_bytes_read_u8(int64_t h);
uint16_t arca_bytes_read_u16_be(int64_t h);
uint16_t arca_bytes_read_u16_le(int64_t h);
uint32_t arca_bytes_read_u32_be(int64_t h);
double arca_bytes_read_f32_le(int64_t h);
double arca_bytes_read_f64_be(int64_t h);
const char* arca_bytes_read_str(int64_t h, int64_t n);
int64_t arca_bytes_slice(int64_t h, int64_t start, int64_t end);
const char* arca_bytes_to_hex(int64_t h);
const char* arca_bytes_to_str(int64_t h);
uint16_t arca_crc16_modbus(int64_t h);
uint32_t arca_crc32_ieee(int64_t h);
int64_t arca_bytes_alloc_zero(int64_t n);
int64_t arca_bytes_raw_ptr(int64_t h);
int64_t arca_bytes_clone(int64_t h);
void arca_bytes_copy_from(int64_t dst_h, int64_t src_h);
void arca_bytes_set_u8(int64_t h, int64_t idx, int32_t v);
void arca_bytes_fill_rgba(int64_t h, int64_t w, int64_t hh, int64_t rgba);
void arca_bytes_stamp_circle(int64_t h, int64_t w, int64_t hh, double cx, double cy, double radius, int64_t rgba, double hardness, int64_t mode);
void arca_bytes_flood_fill(int64_t h, int64_t w, int64_t hh, int64_t sx, int64_t sy, int64_t rgba, int64_t tol);
int64_t arca_bytes_get_pixel_rgba(int64_t h, int64_t w, int64_t hh, int64_t x, int64_t y);
void arca_bytes_blend_layer(int64_t dst_h, int64_t src_h, int64_t w, int64_t hh, double opacity, int64_t blend_mode);
void arca_bytes_clear(int64_t h);
int32_t arca_bytes_is_empty(int64_t h);
int64_t arca_bytes_cap(int64_t h);
int32_t arca_bytes_reserve(int64_t h, int64_t extra);
void arca_bytes_write_u32_le(int64_t h, int64_t v);
uint32_t arca_bytes_read_u32_le(int64_t h);
void arca_bytes_write_i64_le(int64_t h, int64_t v);
int64_t arca_bytes_read_i64_le(int64_t h);
void arca_bytes_write_i64_be(int64_t h, int64_t v);
int64_t arca_bytes_read_i64_be(int64_t h);
int64_t arca_bytes_find(int64_t h, int64_t start, const char* needle);
const char* arca_bytes_slice_str(int64_t h, int64_t start, int64_t end);
int32_t arca_str_eq_ci(const char* a, const char* b);
int32_t arca_str_is_blank(const char* s);
const char* arca_str_strip_prefix(const char* s, const char* prefix);
const char* arca_str_strip_suffix(const char* s, const char* suffix);
const char* arca_str_pad_left(const char* s, int64_t width, const char* pad);
const char* arca_str_pad_right(const char* s, int64_t width, const char* pad);
