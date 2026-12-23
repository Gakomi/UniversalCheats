"""Lets a game run without a trainer, to compare. Used as PROBE=idle.py."""
import sys
import time

time.sleep(float(sys.argv[1]) * 60)
