// Lists and searches the values of a running game, a little in every frame.
#pragma once
#include "runtime.h"

#include <deque>
#include <vector>

/// Addresses that a walk has visited. Many small tables, as making one large
/// table grow would stop the game for a moment.
class Seen {
public:
    /// False if it was there already.
    bool insert(const void* object);
    size_t size() const { return count; }

private:
    struct Table {
        std::vector<uintptr_t> cells;
        size_t used = 0;
    };
    static size_t place(const Table&, uintptr_t key);
    std::vector<Table> tables = std::vector<Table>(256);
    size_t count = 0;
};

/// Values and objects no longer needed. Freeing many handles takes time too.
class Trash {
public:
    void add(std::deque<Slot>&& list);
    void add(std::deque<Ref>&& list);
    bool empty() const { return slots.empty() && nodes.empty(); }
    void step();

private:
    std::deque<std::deque<Slot>> slots;
    std::deque<std::deque<Ref>> nodes;
};
extern Trash& trash;

/// Work that is spread over many frames.
class Job {
public:
    virtual ~Job() = default;
    /// A short piece of work. False once everything is done.
    virtual bool step() = 0;
    virtual void finish() = 0;
};

/// Visits active components, static fields of the game's classes and what they
/// refer to. Breadth first, so that every object gets its shortest name.
class Walk : public Job {
public:
    ~Walk() override;
    bool step() override;

protected:
    /// Include classes of the engine.
    bool engine = false;
    uint8_t depth = 8;
    uint32_t elements = 4096;
    /// Visit what is inside an object only after all other objects. Slower.
    bool ordered = false;

    /// An object where names begin. Followed by the values in it by default.
    virtual void begin(Ref&& root) { queue.push_back(std::move(root)); }
    /// A value of the object at this address. False ends the walk.
    virtual bool value(const Ref&, const char* object, uint32_t offset, const Member&) = 0;
    bool stopped = false;
    /// The game has more objects than a walk looks at.
    bool cut = false;

private:
    void component(size_t index);
    uint32_t parts(const Ref&, const char* object) const;
    void visit(const Ref&, const char* object, uint32_t from, uint32_t to);
    void refer(const Ref& from, const char* object, uint32_t offset);

    enum { START, COMPONENTS, CLASSES, VALUES } stage = START;
    uintptr_t list = 0; // Strong handle of the array with all components
    size_t index = 0, count = 0;
    uint32_t order = 0;
    std::deque<Ref> queue;
    Seen seen;
    // The object being visited, and the array element to continue with.
    Ref current;
    uint32_t element = 0;
};
