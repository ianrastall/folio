#pragma once

// Worker threads for calls into the core, which work on the calling thread. Results come back to
// the GUI thread through post(), which drops them if the receiver is gone.

#include <QMetaObject>
#include <QObject>
#include <QPointer>

#include <condition_variable>
#include <deque>
#include <functional>
#include <mutex>
#include <stop_token>
#include <thread>
#include <utility>

namespace folio {

// Runs `work` on the receiver's thread later, unless the receiver has been destroyed by then.
template <typename Work>
void post(QObject* receiver, Work&& work)
{
    QMetaObject::invokeMethod(
        receiver,
        [guard = QPointer<QObject>(receiver), work = std::forward<Work>(work)]() mutable {
            if (guard) {
                work();
            }
        },
        Qt::QueuedConnection);
}

// One thread running tasks in the order they were queued. Destroying it joins: it first finishes
// the queued tasks when `finishQueued` is set, and otherwise drops them and stops the running one.
class TaskQueue {
public:
    using Task = std::function<void(std::stop_token)>;

    explicit TaskQueue(bool finishQueued = false)
        : finishQueued_(finishQueued)
        , thread_([this] { run(); })
    {
    }

    TaskQueue(const TaskQueue&) = delete;
    TaskQueue& operator=(const TaskQueue&) = delete;

    ~TaskQueue()
    {
        {
            const std::lock_guard lock(mutex_);
            done_ = true;
            if (!finishQueued_) {
                tasks_.clear();
                current_.request_stop();
            }
        }
        ready_.notify_one();
        thread_.join();
    }

    void submit(Task task)
    {
        {
            const std::lock_guard lock(mutex_);
            tasks_.push_back(std::move(task));
        }
        ready_.notify_one();
    }

    // Drops queued tasks and asks the running one to stop.
    void cancel()
    {
        const std::lock_guard lock(mutex_);
        tasks_.clear();
        current_.request_stop();
    }

private:
    void run()
    {
        for (;;) {
            Task task;
            std::stop_token stop;
            {
                std::unique_lock lock(mutex_);
                ready_.wait(lock, [this] { return done_ || !tasks_.empty(); });
                if (tasks_.empty()) {
                    return;
                }
                task = std::move(tasks_.front());
                tasks_.pop_front();
                current_ = std::stop_source{};
                stop = current_.get_token();
            }
            task(stop);
        }
    }

    std::mutex mutex_;
    std::condition_variable ready_;
    std::deque<Task> tasks_;
    std::stop_source current_;
    bool finishQueued_;
    bool done_ = false;
    std::jthread thread_;
};

// One pending task: submitting replaces a queued task and asks the running one to stop.
class LatestJob {
public:
    using Task = std::function<void(std::stop_token)>;

    LatestJob()
        : thread_([this] { run(); })
    {
    }

    LatestJob(const LatestJob&) = delete;
    LatestJob& operator=(const LatestJob&) = delete;

    ~LatestJob()
    {
        {
            const std::lock_guard lock(mutex_);
            done_ = true;
            pending_ = {};
            current_.request_stop();
        }
        ready_.notify_one();
        thread_.join();
    }

    void submit(Task task)
    {
        {
            const std::lock_guard lock(mutex_);
            current_.request_stop();
            pending_ = std::move(task);
        }
        ready_.notify_one();
    }

    void cancel()
    {
        const std::lock_guard lock(mutex_);
        pending_ = {};
        current_.request_stop();
    }

private:
    void run()
    {
        for (;;) {
            Task task;
            std::stop_token stop;
            {
                std::unique_lock lock(mutex_);
                ready_.wait(lock, [this] { return done_ || pending_; });
                if (done_) {
                    return;
                }
                task = std::exchange(pending_, {});
                current_ = std::stop_source{};
                stop = current_.get_token();
            }
            task(stop);
        }
    }

    std::mutex mutex_;
    std::condition_variable ready_;
    std::stop_source current_;
    Task pending_;
    bool done_ = false;
    std::jthread thread_;
};

}
