// Prints what libdjinterop reads from a key's Engine library, as JSON for check.py.

#include <cstdio>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>

#include <djinterop/djinterop.hpp>

namespace
{
std::string quoted(const std::string& text)
{
    std::ostringstream out;
    out << '"';
    for (const unsigned char c : text)
    {
        if (c == '"' || c == '\\')
            out << '\\' << c;
        else if (c < 0x20)
            out << "\\u" << std::hex << std::setw(4) << std::setfill('0') << int{c} << std::dec;
        else
            out << c;
    }
    out << '"';
    return out.str();
}

std::string colour(const djinterop::pad_color& c)
{
    char text[8];
    std::snprintf(text, sizeof text, "#%02X%02X%02X", c.r, c.g, c.b);
    return quoted(text);
}

/// The items `print` writes, between commas.
template <typename Items, typename Print>
void array(const Items& items, Print print)
{
    const char* between = "";
    std::cout << '[';
    for (const auto& item : items)
    {
        std::cout << between;
        between = ",";
        print(item);
    }
    std::cout << ']';
}

void print_track(const djinterop::track& track)
{
    const auto s = track.snapshot();
    std::cout << "{\"id\":" << track.id() << ",\"title\":" << quoted(s.title.value_or(""))
              << ",\"artist\":" << quoted(s.artist.value_or(""))
              << ",\"album\":" << quoted(s.album.value_or(""))
              << ",\"genre\":" << quoted(s.genre.value_or(""))
              << ",\"path\":" << quoted(s.relative_path.value_or(""))
              << ",\"bpm\":" << s.bpm.value_or(0) << ",\"rating\":" << s.rating.value_or(0)
              << ",\"key\":" << (s.key ? static_cast<int>(*s.key) : -1)
              << ",\"duration_ms\":" << s.duration.value_or(std::chrono::milliseconds{0}).count()
              << ",\"file_bytes\":" << s.file_bytes.value_or(0)
              << ",\"rate\":" << s.sample_rate.value_or(0)
              << ",\"samples\":" << s.sample_count.value_or(0)
              << ",\"main_cue\":" << s.main_cue.value_or(-1)
              << ",\"waveform\":" << s.waveform.size() << ",\"grid\":";
    array(s.beatgrid, [](const auto& m) {
        std::cout << '[' << m.index << ',' << m.sample_offset << ']';
    });
    std::cout << ",\"cues\":";
    array(s.hot_cues, [](const auto& c) {
        if (!c)
            std::cout << "null";
        else
            std::cout << "{\"name\":" << quoted(c->label) << ",\"at\":" << c->sample_offset
                      << ",\"colour\":" << colour(c->color) << '}';
    });
    std::cout << ",\"loops\":";
    array(s.loops, [](const auto& l) {
        if (!l)
            std::cout << "null";
        else
            std::cout << "{\"name\":" << quoted(l->label) << ",\"at\":" << l->start_sample_offset
                      << ",\"end\":" << l->end_sample_offset
                      << ",\"colour\":" << colour(l->color) << '}';
    });
    std::cout << '}';
}

void print_list(const djinterop::playlist& list)
{
    std::cout << "{\"name\":" << quoted(list.name()) << ",\"tracks\":";
    array(list.tracks(), [](const auto& t) { std::cout << t.id(); });
    std::cout << ",\"children\":";
    array(list.children(), print_list);
    std::cout << '}';
}
}  // namespace

int main(int argc, char** argv)
{
    if (argc != 2)
    {
        std::cerr << "usage: engine_read KEY\n";
        return 2;
    }
    try
    {
        auto db = djinterop::engine::load_database(std::string{argv[1]} + "/Engine Library");
        db.verify();
        std::cout << std::setprecision(12) << "{\"tracks\":";
        array(db.tracks(), print_track);
        std::cout << ",\"playlists\":";
        array(db.root_playlists(), print_list);
        std::cout << "}\n";
    }
    catch (const std::exception& e)
    {
        std::cerr << e.what() << '\n';
        return 1;
    }
    return 0;
}
