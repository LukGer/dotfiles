package inbox

import (
	"path/filepath"
	"reflect"
	"testing"
)

func TestMarksRoundTripAndMissingFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "ghd", "inbox-marks.json")
	if marks, err := LoadMarks(path); err != nil || len(marks) != 0 {
		t.Fatalf("missing file: %v %v", marks, err)
	}
	want := map[string]Mark{"o/r#1": {Read: at(1)}, "o/r#2": {Unread: at(2)}}
	if err := SaveMarks(path, want); err != nil {
		t.Fatal(err)
	}
	if got, err := LoadMarks(path); err != nil || !reflect.DeepEqual(got, want) {
		t.Fatalf("got %v %v", got, err)
	}
}

func TestKindJSONName(t *testing.T) {
	for kind, name := range map[Kind]string{Requested: `"review requested"`, BotReview: `"bot review"`, Conflict: `"merge conflict"`} {
		if got, _ := kind.MarshalJSON(); string(got) != name {
			t.Errorf("%d: %s", kind, got)
		}
		var back Kind
		if err := back.UnmarshalJSON([]byte(name)); err != nil || back != kind {
			t.Errorf("%s read back as %d, %v", name, back, err)
		}
	}
	var unknown Kind
	if err := unknown.UnmarshalJSON([]byte(`"nope"`)); err == nil {
		t.Error("unknown name accepted")
	}
}
