// Persistent local whisper.cpp helper. Rust owns validated WAV inputs,
// exclusive output directories, process lifetime, and final artifact publication.
// Built against the local whisper.cpp CLI to share its decoder and subtitle formatters.
#include "whisper.h"
#include <iostream>
#include <sstream>
#include <unistd.h>
#include <poll.h>

static whisper_context *model_context = nullptr;
static whisper_context *load_once(const char *path, whisper_context_params params) {
    if (!model_context) model_context = whisper_init_from_file_with_params(path, params);
    return model_context;
}
static void keep_loaded(whisper_context *) {}
static int decode(whisper_context *ctx, whisper_full_params params, const float *samples, int count, int processors) {
    params.token_timestamps = true;
    params.progress_callback = [](whisper_context *, whisper_state *, int percent, void *) {
        fprintf(stderr, "progress = %d%%\n", percent);
    };
    return whisper_full_parallel(ctx, params, samples, count, processors);
}
#define whisper_full_parallel decode
#define whisper_init_from_file_with_params load_once
#define whisper_free keep_loaded
#define main upstream_cli
#include "cli.cpp"
#undef whisper_full_parallel
#undef main
#undef whisper_free
#undef whisper_init_from_file_with_params

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    const std::string marker = argv[1];
    // Use a single ordered pipe for diagnostics, completion frames and output.
    if (dup2(STDOUT_FILENO, STDERR_FILENO) == -1) return 2;
    std::vector<std::string> args = {"whisper-cli"};
    args.insert(args.end(), argv + 2, argv + argc);
    args.insert(args.end(), {"--output-file", "-", "--output-srt", "--file", ""});
    std::string input;
    pollfd request{STDIN_FILENO, POLLIN, 0};
    while (poll(&request, 1, 120000) > 0 && std::getline(std::cin, input)) {
        args.back() = input;
        std::vector<char *> pointers;
        for (auto &arg : args) pointers.push_back(&arg[0]);
        pointers.push_back(nullptr);
        std::ostringstream subtitles;
        auto *previous = std::cout.rdbuf(subtitles.rdbuf());
        int status = upstream_cli(static_cast<int>(args.size()), pointers.data());
        std::cout.rdbuf(previous);
        if (status != 0 || !model_context) return 1;
        std::ostringstream transcript;
        // The Organizer supplies validated mono WAVs and does not enable diarization.
        output_txt(model_context, transcript, whisper_params{}, {});
        auto txt = transcript.str();
        auto srt = subtitles.str();
        std::ostringstream evidence;
        whisper_params evidence_params{};
        evidence_params.output_jsn_full = true;
        output_json(model_context, evidence, evidence_params, {});
        auto json = evidence.str();
        std::cout << '\n' << marker << ' ' << txt.size() << ' ' << srt.size() << ' ' << json.size() << '\n'
                  << txt << srt << json << std::flush;
    }
    if (model_context) whisper_free(model_context);
}
