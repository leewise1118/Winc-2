// Built without optimization by controls.rs. The test finds lines by marker.
#include <cstdio>
#include <cstring>
#include <thread>
#include <chrono>

static int increment(int value) {
    int result = value + 1; // enter-here
    return result;
}

int main(int argc, char **argv) {
    if (argc == 2 && std::strcmp(argv[1], "attach") == 0) {
        // The test can observe progress after detach without touching other processes.
        for (int i = 0; i < 1200; ++i) {
            std::puts("alive");
            std::fflush(stdout);
            std::this_thread::sleep_for(std::chrono::milliseconds(100));
        }
        return 0;
    }
    int total = 0;
    for (int counter = 0; counter < 4; ++counter) {
        total += counter; // log-here
        total = increment(total); // break-here
        total += 1; // next-here
    }
    return total == 14 ? 0 : 1;
}
