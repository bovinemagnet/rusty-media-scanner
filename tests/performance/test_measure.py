"""Tests of what measure.py works out from the app's raw times: python3 tests/performance/test_measure.py"""

import unittest

from measure import FRAME_US, cancel_result, check_found, percentile, scroll_result, spread


class Figures(unittest.TestCase):
    def test_a_percentile_is_one_of_the_samples_by_nearest_rank(self):
        samples = list(range(20, 0, -1))
        self.assertEqual(percentile(samples, 50), 10)
        self.assertEqual(percentile(samples, 95), 19)
        self.assertEqual(percentile(samples, 100), 20)
        self.assertEqual(percentile([7], 95), 7)

    def test_a_spread_is_in_milliseconds(self):
        self.assertEqual(
            spread([1000, 2000, 3000]), {"n": 3, "p50": 2.0, "p95": 3.0, "max": 3.0}
        )


class Scrolling(unittest.TestCase):
    def report(self, **changes):
        report = {
            "moves": 600,
            "refresh_us": 16667,
            "work_us": [4000] * 600,
            "draw_us": [3000] * 600,
            "interval_us": [16667] * 599,
        }
        return report | changes

    def test_frames_are_judged_by_their_work_and_by_when_they_were_shown(self):
        late = int(FRAME_US) + 100
        result = scroll_result(
            self.report(
                work_us=[4000] * 570 + [late] * 30, interval_us=[16667] * 590 + [33334] * 9
            )
        )
        self.assertEqual(result["void"], [])
        self.assertEqual(result["within_budget"], 95.0)
        self.assertEqual(result["on_time"], 98.5)

    def test_a_window_that_was_hidden_or_still_gives_no_result(self):
        few = scroll_result(self.report(work_us=[100] * 200, interval_us=[50000] * 199))
        self.assertIn("frames", few["void"][0])
        still = scroll_result(self.report(moves=1))
        self.assertIn("moved", still["void"][0])

    def test_frames_without_a_signal_time_are_not_passed_over(self):
        result = scroll_result(self.report(work_us=[4000] * 300))
        self.assertIn("work", result["void"][0])


class Cancelling(unittest.TestCase):
    def report(self, **changes):
        return {"whole_us": 400_000, "at_us": [0, 100_000], "late_us": [20_000, 90_000]} | changes

    def test_the_worst_time_counts_and_so_does_where_it_was(self):
        self.assertEqual(
            cancel_result(self.report()),
            {"whole_ms": 400.0, "n": 2, "worst_ms": 90.0, "worst_at_percent": 25},
        )

    def test_a_job_that_mostly_finished_first_gives_no_result(self):
        with self.assertRaises(AssertionError):
            cancel_result(self.report(late_us=[20_000] + [None] * 39, at_us=[0] * 40))


class Searches(unittest.TestCase):
    names = ["one letter", "a word", "every item", "nothing", "cleared", "films", "all types"]

    def report(self, found):
        return {"rows": 100, "results": dict.fromkeys(self.names, [1]), "found": found}

    def test_a_time_counts_only_if_its_search_found_what_it_should(self):
        check_found(self.report([80, 30, 100, 0, 100, 20, 100]))
        for wrong in (
            [80, 30, 99, 0, 100, 20, 100],
            [80, 30, 100, 5, 100, 20, 100],
            [80, 0, 100, 0, 100, 20, 100],
            [80, 30, 100, 0, 100, 100, 100],
        ):
            with self.assertRaises(AssertionError):
                check_found(self.report(wrong))


if __name__ == "__main__":
    unittest.main()
