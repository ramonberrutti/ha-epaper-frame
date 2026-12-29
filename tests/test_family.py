"""Choosing family photos."""

import pytest

from custom_components.epaper_frame.sources.family import FamilyPhotos


@pytest.fixture
def folder(tmp_path):
    folder = tmp_path / "frame"
    (folder / "special").mkdir(parents=True)
    for name in ("a.jpg", "b.JPG", "c.webp", "d.png", "special/rain.jpg"):
        (folder / name).touch()
    return folder


def turn(source: FamilyPhotos, memory: dict) -> str:
    photo = next(source.candidates(memory))
    source.chosen(memory, photo, False)
    return photo.name


def test_only_photos_in_the_folder_itself(folder):
    for name in (".hidden.jpg", "notes.txt", "phone.heic", "phone2.HEIF"):
        (folder / name).touch()
    (folder / "folder.jpg").mkdir()
    source = FamilyPhotos(folder)
    names = sorted(photo.name for photo in source.candidates({}))
    assert names == ["a.jpg", "b.JPG", "c.webp", "d.png"]
    assert source.notes() == ["2 HEIC photos were skipped"]


def test_no_repeat_until_all_were_shown(folder):
    source, memory = FamilyPhotos(folder), {}
    last = None
    for _ in range(20):
        round_ = [turn(source, memory) for _ in range(4)]
        assert len(set(round_)) == 4
        assert round_[0] != last, "the same photo twice in a row"
        last = round_[-1]


def test_a_new_photo_comes_next(folder):
    source, memory = FamilyPhotos(folder), {}
    turn(source, memory)
    (folder / "new.jpg").touch()
    assert turn(source, memory) == "new.jpg"
    assert {turn(source, memory) for _ in range(3)}.isdisjoint({"new.jpg"})


def test_a_photo_shown_by_name_counts(folder):
    source, memory = FamilyPhotos(folder), {}
    first = turn(source, memory)
    for _ in range(3):  # asking again doesn't start a new round
        source.chosen(memory, source.find(first), True)
    source.chosen(memory, source.find("special/rain.jpg"), True)
    assert first not in {turn(source, memory) for _ in range(3)}


def test_deleted_photos_are_forgotten(folder):
    source, memory = FamilyPhotos(folder), {}
    names = [turn(source, memory) for _ in range(4)]
    (folder / names[0]).unlink()
    turn(source, memory)
    assert names[0] not in memory["shown"] + memory["known"]


def test_missing_or_single(tmp_path):
    source, memory = FamilyPhotos(tmp_path / "frame"), {}
    assert list(source.candidates(memory)) == []
    (tmp_path / "frame").mkdir()
    (tmp_path / "frame/a.jpg").touch()
    assert [turn(source, memory) for _ in range(3)] == ["a.jpg"] * 3


def test_find_stays_inside_the_folder(folder):
    secret = folder.parent / "secret.jpg"
    secret.touch()
    (folder / "link.jpg").symlink_to(secret)
    source = FamilyPhotos(folder)
    assert source.find("special/rain.jpg").title == "rain"
    for name in (
        *("", ".", "special", "missing.jpg", "../secret.jpg", "a.jpg/../../secret.jpg"),
        *("link.jpg", "a\0.jpg", str(secret)),
    ):
        assert source.find(name) is None, name
